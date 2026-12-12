param(
    [Parameter(Mandatory=$true)][string]$AppDataRoot,
    [Parameter(Mandatory=$true)][string]$OfflineRoot
)
$ErrorActionPreference = 'Stop'
$doc = Get-Content -Raw -Encoding UTF8 -LiteralPath (Join-Path $PSScriptRoot 'provisioning.json') | ConvertFrom-Json
$python = Join-Path $AppDataRoot $doc.managedPython
if (!(Test-Path -LiteralPath $python -PathType Leaf)) { throw 'Managed Python is required' }
$runtime = Join-Path $AppDataRoot $doc.runtimeRoot
$store = Join-Path $AppDataRoot $doc.storeRoot
$marker = Join-Path $AppDataRoot $doc.dependencyMarker
$requirements = Join-Path $AppDataRoot $doc.dependencyRequirements
$exe = Join-Path $AppDataRoot $doc.dependencyPython

# The desktop host can inherit a module path without Windows PowerShell utilities.
function Get-ResourceDigest($Path) {
    $stream = [IO.File]::OpenRead($Path)
    try {
        $hash = [Security.Cryptography.SHA256]::Create()
        try { return [BitConverter]::ToString($hash.ComputeHash($stream)).Replace('-', '').ToLowerInvariant() }
        finally { $hash.Dispose() }
    } finally { $stream.Dispose() }
}
function Write-ReceiptFile($Path, $Text) {
    [IO.File]::WriteAllText($Path, $Text, [Text.UTF8Encoding]::new($false))
}
function Invoke-CheckedPython($Interpreter, $Arguments) {
    & $Interpreter @Arguments
    if ($LASTEXITCODE -ne 0) { throw "Python exited with $LASTEXITCODE" }
}

$env:PYTHONNOUSERSITE = '1'
$env:PIP_CONFIG_FILE = 'NUL'
$env:PIP_DISABLE_PIP_VERSION_CHECK = '1'
$changed = $false
foreach ($artifact in $doc.artifacts) {
    $archive = Join-Path $OfflineRoot $artifact.relativePath
    $target = Join-Path $AppDataRoot $artifact.target
    $receipt = Join-Path $target ('.resource-' + $artifact.id + '.json')
    if (Test-Path -LiteralPath $receipt) {
        $saved = $null
        try { $saved = Get-Content -Raw -LiteralPath $receipt | ConvertFrom-Json } catch { $saved = $null }
        $missing = @($artifact.requiredFiles | Where-Object { !(Test-Path -LiteralPath (Join-Path $target $_) -PathType Leaf) })
        if ($saved.sha256 -eq $artifact.sha256 -and $saved.version -eq $doc.version -and !$missing.Count) { continue }
    }
    Write-Output ("verify " + $artifact.id)
    if ((Get-Item -LiteralPath $archive).Length -ne $artifact.bytes -or
        (Get-ResourceDigest $archive) -ne $artifact.sha256) {
        throw ("Resource mismatch " + $artifact.id)
    }
    # Python supports ZIP64 CUDA wheels and replaces only the listed regular files.
    $extract = @'
import os, pathlib, shutil, sys, tempfile, zipfile
archive, destination, *names = sys.argv[1:]
root = pathlib.Path(destination)
root.mkdir(parents=True, exist_ok=True)
with zipfile.ZipFile(archive) as z, tempfile.TemporaryDirectory(dir=root) as tmp:
    if sorted(z.namelist()) != sorted(names):
        raise ValueError("Invalid resource inventory")
    for name in names:
        if pathlib.Path(name).name != name or ":" in name or name in ("", ".", ".."):
            raise ValueError("Invalid resource path")
        part = pathlib.Path(tmp) / name
        with z.open(name) as source, part.open("xb") as output:
            shutil.copyfileobj(source, output, 1024*1024)
        os.replace(part, root / name)
'@
    $extract | & $python -I - $archive $target @($artifact.requiredFiles)
    if ($LASTEXITCODE -ne 0) { throw ("Extraction failed " + $artifact.id) }
    Write-ReceiptFile $receipt (@{version=$doc.version; sha256=$artifact.sha256} | ConvertTo-Json)
    if ($artifact.id -eq 'wheels') { $changed = $true }
}
$expected = Get-ResourceDigest $requirements
if ($changed -or !(Test-Path -LiteralPath $exe) -or !(Test-Path -LiteralPath $marker) -or
    (Get-Content -Raw -LiteralPath $marker).Trim() -ne $expected) {
    Write-Output 'prepare Python environment'
    Invoke-CheckedPython $python @('-I','-m','venv',(Join-Path $runtime '.venv'))
    Invoke-CheckedPython $exe @('-I','-m','pip','--isolated','install','--no-index','--only-binary=:all:',
        '--find-links',(Join-Path $store 'wheels'),'-r',$requirements)
    Invoke-CheckedPython $exe @('-I','-m','pip','check')
    Invoke-CheckedPython $exe @('-I','-c','import torch,torchaudio,fastapi,multipart,uvicorn,onnxruntime; from audio_separator.separator import Separator')
    Write-ReceiptFile $marker $expected
}
$config = @{speechManaged=@{
    schemaVersion=1; runtimeRoot=$runtime; storeRoot=$store; managedPython=$python
    launcher=$doc.launcher; executionResource='gpu'; healthPath='/health'; readyTimeoutSecs=90
}}
Write-ReceiptFile (Join-Path $AppDataRoot $doc.hostConfig) ($config | ConvertTo-Json -Depth 4)
