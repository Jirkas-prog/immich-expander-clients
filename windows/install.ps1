[CmdletBinding()]
param(
    [string]$Destination = (Join-Path $env:LOCALAPPDATA 'Programs\VideoTunnel'),
    [string]$EncoderArchive,
    [switch]$NoLaunch
)
$ErrorActionPreference = 'Stop'
$Destination = [IO.Path]::GetFullPath($Destination)
$exe = Join-Path $Destination 'VideoTunnel.exe'
$serverArchiveHash = '4462fd7c7fa6add03d01d6a79c362daabbb404a376d6eee630430c8bb67d5748'
$names = @('ffmpeg-over-ip-server.exe','ffmpeg-real.exe','ffmpeg.exe','ffprobe.exe','LICENSE','LICENSE.ffmpeg','VideoTunnel.exe')
$work = Join-Path ([IO.Path]::GetTempPath()) ('immich-expander-' + [guid]::NewGuid())
$staged = Join-Path $work 'staged'
$backup = Join-Path $work 'previous'
$changed = @()
$stopped = $false
$linksTouched = $false
$hadRun = $false
New-Item -ItemType Directory -Path $staged,$backup | Out-Null
try {
    $binary = Join-Path $PSScriptRoot 'VideoTunnel.exe'
    if (Test-Path -LiteralPath $binary) {
        $expected = (Get-Content -Raw -LiteralPath (Join-Path $PSScriptRoot 'VideoTunnel.sha256')).Trim()
        if ($expected -notmatch '^[a-f0-9]{64}$' -or (Get-FileHash -LiteralPath $binary).Hash -ne $expected) {
            throw 'The packaged desktop binary failed verification.'
        }
    } else {
        $cargo = (Get-Command cargo.exe -ErrorAction SilentlyContinue).Source
        if (!$cargo) { $cargo = Join-Path $env:USERPROFILE '.cargo\bin\cargo.exe' }
        if (!(Test-Path -LiteralPath $cargo)) { throw 'Install Rust for Windows MSVC, or use the prebuilt Windows package.' }
        Push-Location $PSScriptRoot
        try {
            & $cargo build --release --locked
            if ($LASTEXITCODE) { throw 'Rust build failed.' }
            $metadata = & $cargo metadata --format-version 1 --no-deps | ConvertFrom-Json
            $binary = Join-Path $metadata.target_directory 'release\VideoTunnel.exe'
        } finally { Pop-Location }
    }
    if (!$EncoderArchive) { $EncoderArchive = Join-Path $PSScriptRoot 'encoder-v7.zip' }
    if (!(Test-Path -LiteralPath $EncoderArchive)) {
        if ($PSBoundParameters.ContainsKey('EncoderArchive')) { throw 'Encoder archive not found.' }
        $EncoderArchive = Join-Path $work 'encoder.zip'
        Invoke-WebRequest -UseBasicParsing -Uri 'https://github.com/steelbrain/ffmpeg-over-ip/releases/download/v7.0.0/windows-amd64-ffmpeg-over-ip-server.zip' -OutFile $EncoderArchive
    }
    if ((Get-FileHash -LiteralPath $EncoderArchive).Hash -ne $serverArchiveHash) { throw 'Encoder archive checksum mismatch.' }
    Expand-Archive -LiteralPath $EncoderArchive -DestinationPath $staged
    Rename-Item -LiteralPath (Join-Path $staged 'ffmpeg.exe') -NewName 'ffmpeg-real.exe'
    Copy-Item -LiteralPath $binary -Destination (Join-Path $staged 'ffmpeg.exe')
    Copy-Item -LiteralPath $binary -Destination (Join-Path $staged 'VideoTunnel.exe')
    foreach ($name in $names) {
        if (!(Test-Path -LiteralPath (Join-Path $staged $name) -PathType Leaf)) { throw "Missing file: $name" }
    }
    $shell = New-Object -ComObject WScript.Shell
    $startMenu = [Environment]::GetFolderPath('Programs')
    $legacyStartup = Join-Path ([Environment]::GetFolderPath('Startup')) 'Video Tunnel.lnk'
    $legacyMenu = Join-Path $startMenu 'Video Tunnel.lnk'
    $runKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
    $menuPath = Join-Path $startMenu 'Immich Expander.lnk'
    $links = @($menuPath,$legacyMenu,$legacyStartup)
    for ($i=0; $i -lt $links.Count; $i++) {
        if (Test-Path -LiteralPath $links[$i]) { Copy-Item -LiteralPath $links[$i] -Destination (Join-Path $backup "link-$i") }
    }
    $previousRun = (Get-ItemProperty -LiteralPath $runKey -ErrorAction SilentlyContinue).'Immich Expander'
    $hadRun = $null -ne $previousRun
    $auto = $true
    if (Test-Path -LiteralPath $legacyStartup) {
        $approval = (Get-ItemProperty -LiteralPath 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\StartupFolder' -ErrorAction SilentlyContinue).'Video Tunnel.lnk'
        if ($approval -and ($approval[0] -band 1)) { $auto = $false }
    } elseif (Test-Path -LiteralPath $exe) {
        $auto = $hadRun
    }
    $sessionId = (Get-Process -Id $PID).SessionId
    $tray = @(Get-Process -Name VideoTunnel -ErrorAction SilentlyContinue | Where-Object { $_.SessionId -eq $sessionId -and $_.Path -eq $exe })
    if ($tray.Count) {
        $server = @(Get-Process -Name ffmpeg-over-ip-server -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq (Join-Path $Destination 'ffmpeg-over-ip-server.exe') -and $_.SessionId -eq $sessionId })
        $encoding = @(Get-Process -Name ffmpeg,ffmpeg-real,ffprobe -ErrorAction SilentlyContinue | Where-Object { $_.Path -and (Split-Path $_.Path) -eq $Destination -and $_.SessionId -eq $sessionId })
        $owners = @($tray | ForEach-Object Id) + @($server | ForEach-Object Id)
        $established = @(Get-NetTCPConnection -ErrorAction Stop | Where-Object { $_.State -eq 'Established' -and $_.OwningProcess -in $owners })
        if ($encoding.Count -or $established.Count) { throw 'An encoder connection is active. Run setup again when this video finishes.' }
        foreach ($app in $tray) { $app.Kill(); $app.WaitForExit() }
        $stopped = $true
    }
    if (!(Test-Path -LiteralPath $Destination)) { New-Item -Path $Destination -ItemType Directory | Out-Null }
    foreach ($name in $names) {
        $target = Join-Path $Destination $name
        $source = Join-Path $staged $name
        if (Test-Path -LiteralPath $target) {
            if ((Get-FileHash -LiteralPath $source).Hash -eq (Get-FileHash -LiteralPath $target).Hash) { continue }
            Copy-Item -LiteralPath $target -Destination (Join-Path $backup $name)
        }
        $changed += $name
        Copy-Item -LiteralPath $source -Destination $target -Force
    }
    $linksTouched = $true
    $menu = $shell.CreateShortcut($menuPath)
    $menu.TargetPath = $exe
    $menu.WorkingDirectory = $Destination
    $menu.Save()
    if ($auto) {
        if (!(Test-Path -LiteralPath $runKey)) { New-Item -Path $runKey | Out-Null }
        Set-ItemProperty -LiteralPath $runKey -Name 'Immich Expander' -Value ('"'+$exe+'" --tray')
    }
    foreach ($path in @($legacyStartup,$legacyMenu)) {
        if ((Test-Path -LiteralPath $path) -and $shell.CreateShortcut($path).TargetPath -eq $exe) { Remove-Item -LiteralPath $path }
    }
    if (!$NoLaunch) { Start-Process -FilePath $exe -WorkingDirectory $Destination }
    Write-Output "Installed Immich Expander in $Destination"
} catch {
    foreach ($name in $changed) {
        $old = Join-Path $backup $name
        $target = Join-Path $Destination $name
        if (Test-Path -LiteralPath $old) { Copy-Item -LiteralPath $old -Destination $target -Force }
        elseif (Test-Path -LiteralPath $target) { Remove-Item -LiteralPath $target }
    }
    if ($linksTouched) {
        for ($i=0; $i -lt $links.Count; $i++) {
            $saved = Join-Path $backup "link-$i"
            if (Test-Path -LiteralPath $saved) { Copy-Item -LiteralPath $saved -Destination $links[$i] -Force }
            elseif (Test-Path -LiteralPath $links[$i]) { Remove-Item -LiteralPath $links[$i] }
        }
        if ($hadRun) { Set-ItemProperty -LiteralPath $runKey -Name 'Immich Expander' -Value $previousRun }
        else { Remove-ItemProperty -LiteralPath $runKey -Name 'Immich Expander' -ErrorAction SilentlyContinue }
    }
    if ($stopped -and (Test-Path -LiteralPath $exe)) { Start-Process -FilePath $exe -ArgumentList '--tray' -WindowStyle Hidden }
    throw
} finally {
    $root = [IO.Path]::GetFullPath([IO.Path]::GetTempPath()).TrimEnd('\') + '\'
    if ([IO.Path]::GetFullPath($work).StartsWith($root,[StringComparison]::OrdinalIgnoreCase)) { Remove-Item -LiteralPath $work -Recurse -Force }
}
