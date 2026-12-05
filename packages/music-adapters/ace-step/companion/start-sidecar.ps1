$ErrorActionPreference = 'Stop'
$runtimeRoot = Split-Path -Parent $PSScriptRoot
$python = Join-Path $runtimeRoot 'venv/Scripts/python.exe'
if (-not (Test-Path -LiteralPath $python -PathType Leaf)) {
    throw 'ACE-Step dependencies are missing. Install the managed music runtime resources.'
}
$env:PYTHONUTF8 = '1'
& $python -X utf8 (Join-Path $PSScriptRoot 'server.py')
exit $LASTEXITCODE
