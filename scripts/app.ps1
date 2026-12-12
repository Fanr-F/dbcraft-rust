. (Join-Path $PSScriptRoot "env.ps1")
& cargo run --release -p craftdb-app @args
exit $LASTEXITCODE
