param([int]$Port = 0)
$ErrorActionPreference = 'Stop'
for ($i=0; $i -lt ($args.Count-1); $i++) {
    if ($args[$i] -eq '--port') { $Port = [int]$args[$i+1] }
}
if ($Port -lt 1 -or $Port -gt 65535) { throw 'Expected managed port' }
if (-not $env:BGX_TTS_STORE_ROOT) { throw 'Missing model store' }
$python = Join-Path $PSScriptRoot '.venv/Scripts/python.exe'
if (-not (Test-Path -LiteralPath $python)) { throw 'Provision the companion environment first' }
$env:BGX_VOCALSEP_PORT = [string]$Port
& $python (Join-Path $PSScriptRoot 'sidecar_server.py')
exit $LASTEXITCODE
