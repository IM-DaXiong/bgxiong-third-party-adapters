param(
    [Parameter(Mandatory=$true)][string]$SdkRoot,
    [Parameter(Mandatory=$true)][string]$SdkCli,
    [Parameter(Mandatory=$true)][string]$OutputDirectory
)
$ErrorActionPreference = 'Stop'
$turboProject = $PSScriptRoot
if (Test-Path -LiteralPath $OutputDirectory) { throw 'Output must be a new directory' }
$previousFlags = $env:CARGO_ENCODED_RUSTFLAGS
$cargoCache = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
$publicRepo = (Resolve-Path (Join-Path $turboProject '../../..')).Path
$publicSdk = (Resolve-Path (Join-Path $turboProject "../../../../bgxiong-adapter-sdk")).Path
$remap = @('--remap-path-prefix==/bgx-author')
foreach ($mapping in @(@($cargoCache, '/bgx-cargo'), @($publicRepo, '/bgx-adapters'), @($publicSdk, '/bgx-sdk'))) {
    $path = [IO.Path]::GetFullPath($mapping[0])
    $remap += "--remap-path-prefix=$path=$($mapping[1])"
    $remap += "--remap-path-prefix=$($path.Replace('\', '/'))=$($mapping[1])"
}
$env:CARGO_ENCODED_RUSTFLAGS = $remap -join [char]31
Push-Location $turboProject
try {
    & cargo +1.95.0 build --release --locked --offline --target wasm32-wasip2
    if ($LASTEXITCODE -ne 0) { throw 'WASM build failed' }
    Copy-Item -LiteralPath (Join-Path $turboProject 'target/wasm32-wasip2/release/bgx_minimax_h3_r2v.wasm') -Destination (Join-Path $turboProject 'adapter.wasm')
    $turboManifest = Join-Path $turboProject 'manifest.json'
    $manifestText = (Get-Content -LiteralPath (Join-Path $turboProject "manifest.template.json") -Raw -Encoding UTF8)
    $previousDigest = ($manifestText | ConvertFrom-Json).artifactSha256
    $artifactDigest = (Get-FileHash -LiteralPath (Join-Path $turboProject 'adapter.wasm') -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($previousDigest -notmatch '^[0-9a-f]{64}$') { throw 'Invalid manifest artifact digest' }
    [IO.File]::WriteAllText($turboManifest, $manifestText.Replace($previousDigest, $artifactDigest).Replace("`r`n", "`n"), [Text.UTF8Encoding]::new($false))
    $turboManifestHash = (Get-FileHash -LiteralPath $turboManifest -Algorithm SHA256).Hash.ToLowerInvariant()
    $turboInventory = $artifactDigest + " adapter.wasm`n" + $turboManifestHash + " manifest.json`n"
    [IO.File]::WriteAllText((Join-Path $turboProject 'manifest.sha256'), $turboInventory, [Text.UTF8Encoding]::new($false))
    & $SdkCli pack --sdk $SdkRoot --project $turboProject --out $OutputDirectory
    if ($LASTEXITCODE -ne 0) { throw 'SDK pack failed' }
} finally {
    $env:CARGO_ENCODED_RUSTFLAGS = $previousFlags
    Pop-Location
}
