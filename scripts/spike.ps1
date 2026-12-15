. (Join-Path $PSScriptRoot "env.ps1")
& cargo run --release -p dbcraft-spike @args
exit $LASTEXITCODE
