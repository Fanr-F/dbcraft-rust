. (Join-Path $PSScriptRoot "env.ps1")
& cargo @args
exit $LASTEXITCODE
