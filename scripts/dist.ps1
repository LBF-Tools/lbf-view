# SPDX-License-Identifier: MIT
# Builds and packages a portable zip: <exe>-<version>-<arch>.zip
#   ./scripts/dist.ps1 [-Target x86_64-pc-windows-msvc] [-Version 0.1.0] [-Out dist]
param(
    [string]$Target = "x86_64-pc-windows-msvc",
    [string]$Version = "",
    [string]$Out = "dist"
)
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Push-Location $root
try {
    $meta = Get-Content lbf-tool.json -Raw | ConvertFrom-Json
    if (-not $Version) {
        $Version = (Select-String -Path Cargo.toml -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
    }
    $arch = if ($Target -like "aarch64*") { "arm64" } else { "x64" }

    cargo build --release --locked --target $Target -p $meta.package
    if ($LASTEXITCODE) { throw "build failed" }
    if ($meta.shellextPackage) {
        # The Explorer extension must unwind (never abort explorer.exe).
        cargo build --profile release-shellext --locked --target $Target -p $meta.shellextPackage
        if ($LASTEXITCODE) { throw "shell extension build failed" }
    }

    $name = "$($meta.exe)-$Version-$arch"
    $stage = Join-Path $Out $name
    if (Test-Path $stage) { Remove-Item $stage -Recurse -Force }
    New-Item -ItemType Directory -Force $stage | Out-Null
    Copy-Item "target/$Target/release/$($meta.exe).exe" $stage
    if ($meta.shellextDll) { Copy-Item "target/$Target/release-shellext/$($meta.shellextDll).dll" $stage }
    Copy-Item LICENSE $stage
    @"
$($meta.name) $Version ($arch)

Portable: run $($meta.exe).exe from any folder. Create an empty file named "portable"
next to it to keep settings in this folder instead of %APPDATA%\LBF.

Source, help and issues: https://github.com/LBF-Tools
License: MIT (see LICENSE)
"@ | Set-Content (Join-Path $stage "README.txt") -Encoding utf8

    $zip = Join-Path $Out "$name.zip"
    if (Test-Path $zip) { Remove-Item $zip -Force }
    Compress-Archive -Path "$stage/*" -DestinationPath $zip
    Write-Host "packaged $zip"
}
finally {
    Pop-Location
}
