param(
    [Parameter(Mandatory=$true)][string]$SdkRoot,
    [Parameter(Mandatory=$true)][string]$SdkCli,
    [Parameter(Mandatory=$true)][string]$OutputDirectory
)
$ErrorActionPreference = 'Stop'
$echoProject = $PSScriptRoot
if (Test-Path -LiteralPath $OutputDirectory) { throw 'Output must be a new directory' }
$previousFlags = $env:CARGO_ENCODED_RUSTFLAGS
$cargoCache = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
$publicRepo = (Resolve-Path (Join-Path $echoProject '../../..')).Path
$publicSdk = (Resolve-Path (Join-Path $echoProject "../../../../bgxiong-adapter-sdk")).Path
$remap = @('--remap-path-prefix==/bgx-author')
foreach ($mapping in @(@($cargoCache, '/bgx-cargo'), @($publicRepo, '/bgx-adapters'), @($publicSdk, '/bgx-sdk'))) {
    $path = [IO.Path]::GetFullPath($mapping[0])
    $remap += "--remap-path-prefix=$path=$($mapping[1])"
    $remap += "--remap-path-prefix=$($path.Replace('\', '/'))=$($mapping[1])"
}
$env:CARGO_ENCODED_RUSTFLAGS = $remap -join [char]31
Push-Location $echoProject
try {
    & cargo +1.95.0 build --release --locked --offline --target wasm32-wasip2
    if ($LASTEXITCODE -ne 0) { throw 'WASM build failed' }
    Copy-Item -LiteralPath (Join-Path $echoProject 'target/wasm32-wasip2/release/bgx_echov3_flash.wasm') -Destination (Join-Path $echoProject 'adapter.wasm')
    $echoManifest = Join-Path $echoProject 'manifest.json'
    $manifestText = (Get-Content -LiteralPath (Join-Path $echoProject "manifest.template.json") -Raw -Encoding UTF8)
    $previousDigest = ($manifestText | ConvertFrom-Json).artifactSha256
    $artifactDigest = (Get-FileHash -LiteralPath (Join-Path $echoProject 'adapter.wasm') -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($previousDigest -notmatch '^[0-9a-f]{64}$') { throw 'Invalid manifest artifact digest' }
    [IO.File]::WriteAllText($echoManifest, $manifestText.Replace($previousDigest, $artifactDigest).Replace("`r`n", "`n"), [Text.UTF8Encoding]::new($false))
    $echoManifestHash = (Get-FileHash -LiteralPath $echoManifest -Algorithm SHA256).Hash.ToLowerInvariant()
    $echoInventory = $artifactDigest + " adapter.wasm`n" + $echoManifestHash + " manifest.json`n"
    [IO.File]::WriteAllText((Join-Path $echoProject 'manifest.sha256'), $echoInventory, [Text.UTF8Encoding]::new($false))
    & $SdkCli pack --sdk $SdkRoot --project $echoProject --out $OutputDirectory
    if ($LASTEXITCODE -ne 0) { throw 'SDK pack failed' }
} finally {
    $env:CARGO_ENCODED_RUSTFLAGS = $previousFlags
    Pop-Location
}
