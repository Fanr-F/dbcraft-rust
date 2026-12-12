. (Join-Path $PSScriptRoot "env.ps1")
& cargo run --release -p craftdb-spike @args
exit $LASTEXITCODE
