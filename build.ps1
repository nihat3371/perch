# Builds the Rust Perch into this folder (stop a running Perch first; the exe is locked while it runs)
$cargo = Join-Path $env:USERPROFILE ".cargo\bin\cargo.exe"
if (-not (Test-Path $cargo)) { $cargo = "cargo" }
& $cargo build --release --manifest-path "$PSScriptRoot\rs\Cargo.toml"
if ($?) { Copy-Item -Force "$PSScriptRoot\rs\target\release\Perch.exe" "$PSScriptRoot\Perch.exe" }
