[CmdletBinding()]
param(
    [string]$OutputDirectory,
    [string]$EncoderArchive,
    [string]$Binary
)
$ErrorActionPreference = 'Stop'
if (!$OutputDirectory) { $OutputDirectory = Join-Path $PSScriptRoot 'target\package' }
$version = [regex]::Match((Get-Content -Raw -LiteralPath (Join-Path $PSScriptRoot 'Cargo.toml')), '(?m)^version = "(\d+\.\d+\.\d+)"').Groups[1].Value
if (!$version) { throw 'Missing client version.' }
$compiler = Join-Path $env:SystemRoot 'Microsoft.NET\Framework64\v4.0.30319\csc.exe'
if (!(Test-Path -LiteralPath $compiler)) { throw 'Install the .NET Framework 4.x Windows compiler.' }
if (!$Binary) {
    $cargo = (Get-Command cargo.exe -ErrorAction SilentlyContinue).Source
    if (!$cargo) { $cargo = Join-Path $env:USERPROFILE '.cargo\bin\cargo.exe' }
    $manifest = Join-Path $PSScriptRoot 'Cargo.toml'
    # Rust includes source locations in panic messages. Keep the builder's profile and
    # checkout out of the shipped application, including code from the Cargo cache.
    $priorFlags = $env:CARGO_ENCODED_RUSTFLAGS
    try {
        $root = Split-Path $PSScriptRoot -Parent
        $flags = @("--remap-path-prefix=$env:USERPROFILE=/build/home", "--remap-path-prefix=$root=/build/src")
        if ($env:CARGO_HOME) { $flags += "--remap-path-prefix=$env:CARGO_HOME=/build/cargo" }
        if ($priorFlags) { $flags = @($priorFlags) + $flags }
        $env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]31
        & $cargo build --manifest-path $manifest --release --locked
        if ($LASTEXITCODE) { throw 'Rust build failed.' }
    } finally { $env:CARGO_ENCODED_RUSTFLAGS = $priorFlags }
    $metadata = & $cargo metadata --manifest-path $manifest --format-version 1 --no-deps | ConvertFrom-Json
    $Binary = Join-Path $metadata.target_directory 'release\VideoTunnel.exe'
}
if ((Get-Item -LiteralPath $Binary).VersionInfo.ProductVersion -ne $version) { throw 'Build the current client before packaging.' }
$text=[Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes((Get-Item -LiteralPath $Binary).FullName))
if ($text.Contains($env:USERPROFILE) -or $text.Contains((Split-Path $PSScriptRoot -Parent))) {
    throw 'The binary contains local paths. Rebuild with package.ps1 without -Binary.'
}
$install = Join-Path $PSScriptRoot 'install.ps1'
$encoderHash = [regex]::Match((Get-Content -Raw -LiteralPath $install), 'serverArchiveHash\s*=\s*''([a-f0-9]{64})''').Groups[1].Value
if (!$encoderHash) { throw 'Missing encoder archive hash.' }
$outDir = [IO.Path]::GetFullPath($OutputDirectory)
[IO.Directory]::CreateDirectory($outDir) | Out-Null
$work = Join-Path ([IO.Path]::GetTempPath()) ('expander-package-' + [guid]::NewGuid().ToString('N'))
$stage = Join-Path $work 'package'
[IO.Directory]::CreateDirectory($stage) | Out-Null
try {
    $archive = Join-Path $stage 'encoder-v7.zip'
    if ($EncoderArchive) { Copy-Item -LiteralPath $EncoderArchive -Destination $archive }
    else {
        Invoke-WebRequest -UseBasicParsing -Uri 'https://github.com/steelbrain/ffmpeg-over-ip/releases/download/v7.0.0/windows-amd64-ffmpeg-over-ip-server.zip' -OutFile $archive
    }
    if ((Get-FileHash -LiteralPath $archive).Hash -ne $encoderHash) { throw 'Encoder archive checksum mismatch.' }
    Copy-Item -LiteralPath $Binary -Destination (Join-Path $stage 'VideoTunnel.exe')
    Copy-Item -LiteralPath $install,(Join-Path $PSScriptRoot 'README.md') -Destination $stage
    $clientHash = (Get-FileHash -LiteralPath (Join-Path $stage 'VideoTunnel.exe')).Hash.ToLowerInvariant()
    Set-Content -LiteralPath (Join-Path $stage 'VideoTunnel.sha256') -Value $clientHash -Encoding ascii
    $stem = "Immich-Expander-$version-Windows-x64"
    $zip = Join-Path $work "$stem.zip"
    $setup = Join-Path $work "$stem-Setup.exe"
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    [IO.Compression.ZipFile]::CreateFromDirectory($stage, $zip, [IO.Compression.CompressionLevel]::Fastest, $false)
    $zipHash = (Get-FileHash -LiteralPath $zip).Hash
    $source = Join-Path $work 'PackageInfo.cs'
    @"
[assembly: System.Reflection.AssemblyVersion("$version.0")]
[assembly: System.Reflection.AssemblyProduct("Immich Expander")]
[assembly: System.Reflection.AssemblyTitle("Immich Expander Setup")]
static class PackageInfo {
    internal const string Version = "$version";
    internal const string Archive = "$zipHash";
    internal const string Encoder = "$encoderHash";
    internal const string Client = "$clientHash";
}
"@ | Set-Content -LiteralPath $source -Encoding ascii
    $installer = Join-Path $PSScriptRoot 'installer'
    & $compiler /nologo /target:winexe /platform:x64 /optimize+ /codepage:65001 "/out:$setup" "/resource:$zip,Payload.zip" "/win32icon:$PSScriptRoot\client.ico" "/win32manifest:$installer\app.manifest" /reference:System.IO.Compression.FileSystem.dll /reference:System.IO.Compression.dll $source (Join-Path $installer 'Setup.cs')
    if ($LASTEXITCODE) { throw 'Installer build failed.' }
    $verify = Start-Process -FilePath $setup -ArgumentList '--verify-only' -WindowStyle Hidden -Wait -PassThru
    if ($verify.ExitCode) { throw 'Setup payload verification failed.' }
    foreach ($artifact in @($zip,$setup)) {
        $name = [IO.Path]::GetFileName($artifact)
        $target = Join-Path $outDir $name
        $hash = (Get-FileHash -LiteralPath $artifact).Hash.ToLowerInvariant()
        Copy-Item -LiteralPath $artifact -Destination $target -Force
        Set-Content -LiteralPath "$target.sha256" -Value "$hash  $name" -Encoding ascii
        Write-Output "$hash  $target"
    }
} finally {
    if ((Split-Path $work -Leaf) -match '^expander-package-[0-9a-f]{32}$' -and (Split-Path $work -Parent) -eq [IO.Path]::GetTempPath().TrimEnd('\')) {
        Remove-Item -LiteralPath $work -Recurse -Force
    }
}
