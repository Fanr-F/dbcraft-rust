param(
    [Parameter(Position = 0)]
    [string]$Exe = "",
    [string]$Pfx = $env:CRAFTDB_SIGN_PFX,
    [string]$Password = $env:CRAFTDB_SIGN_PASSWORD,
    [string]$Thumbprint = $env:CRAFTDB_SIGN_THUMBPRINT,
    [string]$TimestampUrl = $env:CRAFTDB_SIGN_TIMESTAMP_URL
)

$ErrorActionPreference = "Stop"
$ProjectRoot = Split-Path -Parent $PSScriptRoot
if (-not $Exe) {
    $Exe = Join-Path $ProjectRoot "target\x86_64-pc-windows-gnu\release\craftdb.exe"
}
if (-not (Test-Path -LiteralPath $Exe)) {
    throw "找不到要签名的 exe：$Exe"
}

$signTool = (Get-Command signtool.exe -ErrorAction SilentlyContinue | Select-Object -First 1).Source
if (-not $signTool) {
    $roots = @(
        (Join-Path "${env:ProgramFiles(x86)}" "Windows Kits\10\bin"),
        (Join-Path "$env:ProgramFiles" "Windows Kits\10\bin")
    )
    foreach ($root in $roots) {
        if (-not $root -or -not (Test-Path -LiteralPath $root)) { continue }
        $candidate = Get-ChildItem -LiteralPath $root -Recurse -Filter signtool.exe -ErrorAction SilentlyContinue |
            Where-Object { $_.FullName -match '\\x64\\' } |
            Sort-Object FullName -Descending |
            Select-Object -First 1
        if ($candidate) {
            $signTool = $candidate.FullName
            break
        }
    }
}
if (-not $TimestampUrl) {
    $TimestampUrl = "http://timestamp.digicert.com"
}
$resolvedExe = (Resolve-Path -LiteralPath $Exe).Path

if ($signTool) {
    $signArgs = @("sign", "/fd", "SHA256", "/tr", $TimestampUrl, "/td", "SHA256")
    if ($Pfx) {
        if (-not (Test-Path -LiteralPath $Pfx)) {
            throw "找不到证书文件：$Pfx"
        }
        $signArgs += @("/f", (Resolve-Path -LiteralPath $Pfx).Path)
        if ($Password) {
            $signArgs += @("/p", $Password)
        }
    } elseif ($Thumbprint) {
        $signArgs += @("/sha1", ($Thumbprint -replace '\s', ''))
    } else {
        throw "请设置 CRAFTDB_SIGN_PFX（PFX 路径）或 CRAFTDB_SIGN_THUMBPRINT（证书指纹）"
    }
    $signArgs += $resolvedExe

    & $signTool @signArgs
    if ($LASTEXITCODE -ne 0) {
        throw "签名失败，signtool 退出码 $LASTEXITCODE"
    }
    & $signTool verify /pa /v $resolvedExe
    if ($LASTEXITCODE -ne 0) {
        throw "签名校验失败，signtool 退出码 $LASTEXITCODE"
    }
    "已使用 signtool 签名并校验：$Exe"
} else {
    if ($Pfx) {
        if (-not (Test-Path -LiteralPath $Pfx)) {
            throw "找不到证书文件：$Pfx"
        }
        $flags = [System.Security.Cryptography.X509Certificates.X509KeyStorageFlags]::EphemeralKeySet
        $cert = New-Object System.Security.Cryptography.X509Certificates.X509Certificate2 -ArgumentList @(
            (Resolve-Path -LiteralPath $Pfx).Path, $Password, $flags
        )
    } elseif ($Thumbprint) {
        $normalized = ($Thumbprint -replace '\s', '').ToUpperInvariant()
        $cert = @(Get-ChildItem Cert:\CurrentUser\My, Cert:\LocalMachine\My -ErrorAction SilentlyContinue) |
            Where-Object { $_.Thumbprint -eq $normalized } |
            Select-Object -First 1
        if (-not $cert) {
            throw "证书存储中找不到指纹为 $normalized 的证书"
        }
    } else {
        throw "请设置 CRAFTDB_SIGN_PFX（PFX 路径）或 CRAFTDB_SIGN_THUMBPRINT（证书指纹）"
    }

    Write-Warning "未找到 signtool.exe，改用 PowerShell Set-AuthenticodeSignature 签名。"
    $signature = Set-AuthenticodeSignature -LiteralPath $resolvedExe -Certificate $cert `
        -HashAlgorithm SHA256 -TimestampServer $TimestampUrl
    if ($signature.Status -ne "Valid") {
        throw "签名校验失败：$($signature.Status) $($signature.StatusMessage)"
    }
    "已使用 Set-AuthenticodeSignature 签名并校验：$Exe"
}
