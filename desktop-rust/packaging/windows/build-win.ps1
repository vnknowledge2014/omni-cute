param(
  [string]$Target = ""
)

$ErrorActionPreference = "Stop"
Set-Location (Join-Path $PSScriptRoot "..\..")

if ([string]::IsNullOrWhiteSpace($Target)) {
  cargo build --release --locked -p pixel-mirror
  Write-Host "Built: $(Resolve-Path target\release\pixel-mirror.exe)"
} else {
  cargo build --release --locked --target $Target -p pixel-mirror
  Write-Host "Built: $(Resolve-Path "target\$Target\release\pixel-mirror.exe")"
}
