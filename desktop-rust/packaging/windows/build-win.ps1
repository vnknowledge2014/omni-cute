$ErrorActionPreference = "Stop"
Set-Location (Join-Path $PSScriptRoot "..\..")
cargo build --release --locked -p pixel-mirror
Write-Host "Built: $(Resolve-Path target\release\pixel-mirror.exe)"
