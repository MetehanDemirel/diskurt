# Builds diskurt + the launcher and (with -Publish) releases them on GitHub.
#   .\build.ps1            build into .\dist
#   .\build.ps1 -Publish   build, then create release v<version> (the launcher updates everyone to it)
# Bump the version in Cargo.toml before publishing.
param([switch]$Publish)
$ErrorActionPreference = "Stop"
Set-Location $PSScriptRoot
$env:CARGO_TARGET_DIR = "$PSScriptRoot\target-dev"
$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value

cargo build --release
Push-Location launcher; cargo build --release; Pop-Location

$dist = "dist"
Remove-Item -Recurse -Force $dist -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force "$dist\pkg" | Out-Null
Copy-Item "target-dev\release\diskurt.exe" "$dist\pkg\diskurt.exe"
Copy-Item "target-dev\release\launcher.exe" "$dist\pkg\launcher.exe"
Set-Content -NoNewline -Path "$dist\pkg\version.txt" -Value $version
Set-Content -NoNewline -Path "$dist\version.txt" -Value $version
Compress-Archive -Path "$dist\pkg\*" -DestinationPath "$dist\diskurt-app.zip" -CompressionLevel Optimal
Copy-Item "target-dev\release\launcher.exe" "$dist\diskurt-setup.exe"
Write-Host "Built diskurt $version in .\dist"

if ($Publish) {
    $ErrorActionPreference = "Continue"
    # ffmpeg lives in its own pre-release (tag "ffmpeg") so it's uploaded only once
    gh release view ffmpeg 2>&1 | Out-Null
    if ($LASTEXITCODE -ne 0) {
        $tmp = Join-Path $env:TEMP "diskurt-ffmpeg"
        New-Item -ItemType Directory -Force $tmp | Out-Null
        if (-not (Test-Path "$tmp\ffmpeg.exe")) {
            Invoke-WebRequest "https://github.com/BtbN/FFmpeg-Builds/releases/download/latest/ffmpeg-n8.1-latest-win64-gpl-8.1.zip" -OutFile "$tmp\ff.zip"
            Expand-Archive "$tmp\ff.zip" "$tmp\x" -Force
            Copy-Item (Get-ChildItem "$tmp\x" -Recurse -Filter ffmpeg.exe | Select-Object -First 1).FullName "$tmp\ffmpeg.exe"
        }
        Compress-Archive -Path "$tmp\ffmpeg.exe" -DestinationPath "$tmp\ffmpeg.zip" -Force
        gh release create ffmpeg "$tmp\ffmpeg.zip" --prerelease --title "ffmpeg (screen share component)" --notes "Static ffmpeg 8.1 build (BtbN, GPL). Downloaded once by the diskurt launcher."
    }
    gh release create "v$version" "$dist\diskurt-setup.exe" "$dist\diskurt-app.zip" "$dist\version.txt" --latest --title "diskurt $version" --notes "Download **diskurt-setup.exe** and run it. It installs to your user folder and keeps diskurt up to date."
}
