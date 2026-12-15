[CmdletBinding()]
param([string]$Destination = (Join-Path $env:LOCALAPPDATA 'Programs\VideoTunnel'), [switch]$NoLaunch)
$ErrorActionPreference = 'Stop'
if (Get-Process VideoTunnel -ErrorAction SilentlyContinue) { throw 'Nejprve ukonči Video Tunnel přes ikonu u hodin.' }
$Destination = [IO.Path]::GetFullPath($Destination)
New-Item -ItemType Directory -Force -Path $Destination | Out-Null
$work = Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid().ToString())
New-Item -ItemType Directory -Path $work | Out-Null
try {
    $zip = Join-Path $work 'server.zip'
    Invoke-WebRequest -UseBasicParsing -Uri 'https://github.com/steelbrain/ffmpeg-over-ip/releases/download/v7.0.0/windows-amd64-ffmpeg-over-ip-server.zip' -OutFile $zip
    if ((Get-FileHash $zip -Algorithm SHA256).Hash -ne '4462fd7c7fa6add03d01d6a79c362daabbb404a376d6eee630430c8bb67d5748') { throw 'Nesouhlasí kontrolní součet kodéru.' }
    Expand-Archive -LiteralPath $zip -DestinationPath $work
    $exe = Join-Path $work 'VideoTunnel.exe'
    $compiler = Join-Path $env:WINDIR 'Microsoft.NET\Framework64\v4.0.30319\csc.exe'
    & $compiler /nologo /target:winexe /platform:x64 /codepage:65001 /reference:System.Windows.Forms.dll /reference:System.Drawing.dll /reference:System.Management.dll /reference:System.Security.dll "/out:$exe" (Join-Path $PSScriptRoot 'VideoTunnel.cs') (Join-Path $PSScriptRoot 'PeerLink.cs')
    if ($LASTEXITCODE -ne 0) { throw 'Kompilace aplikace selhala.' }
    foreach ($name in 'VideoTunnel.exe','ffmpeg-over-ip-server.exe','ffmpeg.exe','ffprobe.exe','LICENSE','LICENSE.ffmpeg') {
        Copy-Item -LiteralPath (Join-Path $work $name) -Destination (Join-Path $Destination $name) -Force
    }
    $shell = New-Object -ComObject WScript.Shell
    $link = $shell.CreateShortcut((Join-Path ([Environment]::GetFolderPath('Programs')) 'Video Tunnel.lnk'))
    $link.TargetPath = Join-Path $Destination 'VideoTunnel.exe'
    $link.WorkingDirectory = $Destination
    $link.Save()
    $startup = $shell.CreateShortcut((Join-Path ([Environment]::GetFolderPath('Startup')) 'Video Tunnel.lnk'))
    $startup.TargetPath = $link.TargetPath
    $startup.WorkingDirectory = $Destination
    $startup.Arguments = '--tray'
    $startup.Save()
    if (!$NoLaunch) { Start-Process -FilePath $link.TargetPath -WorkingDirectory $Destination }
} finally {
    $tempRoot = [IO.Path]::GetFullPath([IO.Path]::GetTempPath()).TrimEnd('\')+'\'
    if ([IO.Path]::GetFullPath($work).StartsWith($tempRoot,[StringComparison]::OrdinalIgnoreCase)) { Remove-Item -LiteralPath $work -Force -Recurse }
}
