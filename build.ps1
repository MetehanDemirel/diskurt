# Builds diskurt and packages a portable folder + zip in .\dist
$ErrorActionPreference = "Stop"
Set-Location $PSScriptRoot
cargo build --release
$dist = "dist\diskurt"
New-Item -ItemType Directory -Force $dist | Out-Null
Copy-Item target\release\diskurt.exe "$dist\diskurt.exe" -Force
if (-not (Test-Path "$dist\ffmpeg.exe")) {
    $tmp = Join-Path $env:TEMP "diskurt-ffmpeg"
    New-Item -ItemType Directory -Force $tmp | Out-Null
    Write-Host "Downloading ffmpeg 8.1 (BtbN, GPL, static)..."
    Invoke-WebRequest "https://github.com/BtbN/FFmpeg-Builds/releases/download/latest/ffmpeg-n8.1-latest-win64-gpl-8.1.zip" -OutFile "$tmp\ff.zip"
    Expand-Archive "$tmp\ff.zip" "$tmp\x" -Force
    Copy-Item (Get-ChildItem "$tmp\x" -Recurse -Filter ffmpeg.exe | Select-Object -First 1).FullName "$dist\ffmpeg.exe"
}
Compress-Archive -Path $dist -DestinationPath "dist\diskurt-portable.zip" -Force
Write-Host "Done: $dist  and  dist\diskurt-portable.zip"

