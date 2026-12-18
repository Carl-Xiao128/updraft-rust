# Builds the Rust version on a Windows PC and puts updraft-app.exe and updraft-rs.exe in dist.
# Needs Rust (https://rustup.rs) and the Visual Studio C++ build tools.
#   powershell -ExecutionPolicy Bypass -File packaging\build_windows.ps1
$ErrorActionPreference = "Stop"
Set-Location (Join-Path $PSScriptRoot "..")
cargo build --release -p updraft-app -p updraft-cli
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
New-Item -ItemType Directory -Force dist | Out-Null
Copy-Item target\release\updraft-app.exe, target\release\updraft-rs.exe dist\ -Force
Copy-Item LICENSE dist\ -Force
Write-Host "built: $(Join-Path (Get-Location) 'dist')"
Write-Host "first check, which changes nothing:  dist\updraft-rs.exe doctor  and  dist\updraft-rs.exe look shot.jpg"
