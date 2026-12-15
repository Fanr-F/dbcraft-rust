param(
    [switch]$SkipBuild,
    [switch]$RequireSign
)

$ErrorActionPreference = "Stop"
. (Join-Path $PSScriptRoot "env.ps1")

if (-not $SkipBuild) {
    & cargo build --release -p dbcraft-app
    if ($LASTEXITCODE -ne 0) {
        exit $LASTEXITCODE
    }
}

$exe = Join-Path $env:CARGO_TARGET_DIR "x86_64-pc-windows-gnu\release\dbcraft.exe"
if (-not (Test-Path -LiteralPath $exe)) {
    throw "构建产物不存在：$exe"
}

$hasSigning = [bool]($env:DBCRAFT_SIGN_PFX -or $env:DBCRAFT_SIGN_THUMBPRINT)
if ($hasSigning) {
    & (Join-Path $PSScriptRoot "sign.ps1") $exe
    if ($LASTEXITCODE -ne 0) {
        exit $LASTEXITCODE
    }
} elseif ($RequireSign) {
    throw "未配置签名证书：请设置 DBCRAFT_SIGN_PFX + DBCRAFT_SIGN_PASSWORD 或 DBCRAFT_SIGN_THUMBPRINT"
} else {
    Write-Warning "未配置签名证书，输出未签名 exe。设置 DBCRAFT_SIGN_PFX + DBCRAFT_SIGN_PASSWORD 或 DBCRAFT_SIGN_THUMBPRINT 后重新运行即可自动签名。"
}

$item = Get-Item -LiteralPath $exe
$hash = Get-FileHash -Algorithm SHA256 -LiteralPath $exe
"产物：$exe"
"大小：{0:N2} MB" -f ($item.Length / 1MB)
"SHA256：$($hash.Hash)"
