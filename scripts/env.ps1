$ProjectRoot = Split-Path -Parent $PSScriptRoot
# Machine-level Rust/Cargo/MSYS2 live in D:\Program Files\Rust and are shared by all projects.
. "D:\Program Files\Rust\env.ps1"
# Project-specific: build output stays inside the project; target is GNU static CRT.
$env:CARGO_TARGET_DIR = Join-Path $ProjectRoot "target"
$env:CARGO_BUILD_TARGET = "x86_64-pc-windows-gnu"
