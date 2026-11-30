param(
    [Parameter(Mandatory=$true)][string]$Sdk,
    [Parameter(Mandatory=$true)][string]$OutputDirectory,
    [switch]$Online
)
$ErrorActionPreference = 'Stop'
$Sdk = (Resolve-Path -LiteralPath $Sdk).Path
$Project = $PSScriptRoot
if (-not [IO.Path]::IsPathFullyQualified($OutputDirectory)) { throw 'OutputDirectory must be absolute.' }
if (Test-Path -LiteralPath $OutputDirectory) { throw 'OutputDirectory must not exist.' }
$RuntimeDirectory = Join-Path $OutputDirectory 'package'
$SdkSource = $Sdk
$Cli = Join-Path $Sdk 'bin/bgx-adapter-v2.exe'
$Worker = Join-Path $Sdk 'bin/bgx-adapter-v2-worker.exe'
foreach ($tool in @($Cli, $Worker)) {
    if (-not (Test-Path -LiteralPath $tool -PathType Leaf)) { throw "Required SDK tool missing: $tool" }
}
$BuildArguments = @('build', '--sdk', $SdkSource, '--project', $Project)
if (-not $Online) { $BuildArguments += '--offline' }
& $Cli @BuildArguments
if ($LASTEXITCODE -ne 0) { throw 'Standard SDK build failed.' }
& $Cli check --sdk $SdkSource --worker $Worker --project $Project
if ($LASTEXITCODE -ne 0) { throw 'Source package validation failed.' }
New-Item -ItemType Directory -Path $OutputDirectory -Force | Out-Null
& $Cli pack --sdk $SdkSource --project $Project --out $RuntimeDirectory
if ($LASTEXITCODE -ne 0) { throw 'Standard SDK pack failed.' }
& $Cli check --sdk $SdkSource --worker $Worker --project $RuntimeDirectory
if ($LASTEXITCODE -ne 0) { throw 'Runtime package validation failed.' }
$Envelope = Get-Content -LiteralPath (Join-Path $Project 'installation-template.json') -Raw -Encoding UTF8 | ConvertFrom-Json
$Envelope.manifestSha256 = (Get-FileHash -LiteralPath (Join-Path $RuntimeDirectory 'manifest.json') -Algorithm SHA256).Hash.ToLowerInvariant()
[IO.File]::WriteAllText((Join-Path $OutputDirectory 'adapter-install.json'), (($Envelope | ConvertTo-Json -Depth 30) -replace "`r`n", "`n"), [Text.UTF8Encoding]::new($false))

Copy-Item -LiteralPath (Join-Path $Project "LICENSE") -Destination (Join-Path $OutputDirectory "LICENSE")
Copy-Item -LiteralPath (Join-Path $Project "README.md") -Destination (Join-Path $OutputDirectory "README.md")

$Manifest = Get-Content -LiteralPath (Join-Path $Project 'manifest.json') -Raw -Encoding UTF8 | ConvertFrom-Json
$ReadmeTxt = @"
Import via Settings → Third-party adapters.
Do not store API keys in this folder.
pluginId=$($Manifest.pluginId)
version=$($Manifest.version)
"@
$InstallTxt = @"
在软件设置 → 第三方适配器 → 安装适配包中导入。
有 adapter-install.json 时选择本目录；否则选择 package 并按作者声明填写安装配置。
需要账号的包由用户在软件中绑定账号/填写密钥，不要将密钥保存到本目录。
安装包校验不代表真实生成通过。
pluginId=$($Manifest.pluginId)
version=$($Manifest.version)
archiveStatus=sdk_package_and_install_envelope_validated
"@
[IO.File]::WriteAllText((Join-Path $OutputDirectory 'README.txt'), (($ReadmeTxt -replace "`r`n", "`n").Trim() + "`n"), [Text.UTF8Encoding]::new($false))
[IO.File]::WriteAllText((Join-Path $OutputDirectory '安装说明.txt'), (($InstallTxt -replace "`r`n", "`n").Trim() + "`n"), [Text.UTF8Encoding]::new($false))


$Inventory = @('adapter-install.json', 'LICENSE', 'README.md', 'README.txt', '安装说明.txt', 'package/adapter.wasm', 'package/manifest.json', 'package/manifest.sha256')
$Lines = foreach ($Rel in $Inventory) {
    $Digest = (Get-FileHash -LiteralPath (Join-Path $OutputDirectory $Rel) -Algorithm SHA256).Hash.ToLowerInvariant()
    "$Digest  $Rel"
}
[IO.File]::WriteAllText((Join-Path $OutputDirectory 'SHA256SUMS'), (($Lines -join "`n") + "`n"), [Text.UTF8Encoding]::new($false))
Write-Output "Installable package: $OutputDirectory"
