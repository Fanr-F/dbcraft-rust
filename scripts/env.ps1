$ProjectRoot = Split-Path -Parent $PSScriptRoot
$env:RUSTUP_HOME = Join-Path $ProjectRoot ".toolchain\rustup"
$env:CARGO_HOME = Join-Path $ProjectRoot ".toolchain\cargo"
$env:CARGO_TARGET_DIR = Join-Path $ProjectRoot "target"
$MingwBin = Join-Path $ProjectRoot ".toolchain\msys64\ucrt64\bin"
$env:CC = Join-Path $MingwBin "gcc.exe"
$env:AR = Join-Path $MingwBin "ar.exe"
$env:CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER = $env:CC
$env:CARGO_BUILD_TARGET = "x86_64-pc-windows-gnu"
# Cargo/libcurl otherwise picks up a stale 127.0.0.1 proxy on this machine.
$env:NO_PROXY = "*"
$env:no_proxy = "*"
$env:PATH = "$MingwBin;$env:CARGO_HOME\bin;$env:PATH"
$env:RUSTUP_TOOLCHAIN = "stable-x86_64-pc-windows-gnu"
