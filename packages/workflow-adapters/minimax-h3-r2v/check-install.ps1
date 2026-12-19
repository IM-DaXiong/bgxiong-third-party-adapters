param(
    [Parameter(Mandatory=$true)][string]$PackedDirectory,
    [Parameter(Mandatory=$true)][string]$TestExecutable,
    [Parameter(Mandatory=$true)][string]$RuntimeDirectory
)
$ErrorActionPreference = 'Stop'
$packed = (Resolve-Path -LiteralPath $PackedDirectory).Path
$test = (Resolve-Path -LiteralPath $TestExecutable).Path
$runtime = (Resolve-Path -LiteralPath $RuntimeDirectory).Path
$manifest = Get-Content -Raw -LiteralPath (Join-Path $packed manifest.json) | ConvertFrom-Json
$expected = Get-Content -Raw -LiteralPath (Join-Path $PSScriptRoot manifest.template.json) | ConvertFrom-Json
if ($manifest.pluginId -cne $expected.pluginId -or $manifest.version -cne $expected.version) {
    throw 'Unexpected package identity'
}
$root = Join-Path $PSScriptRoot ('target/install-check-' + [Guid]::NewGuid().ToString('N'))
$bundle = Join-Path $root 'bundle'
$pkg = Join-Path $bundle 'package'
New-Item -ItemType Directory -Path $pkg | Out-Null
foreach ($name in 'adapter.wasm','manifest.json','manifest.sha256') {
    Copy-Item -LiteralPath (Join-Path $packed $name) -Destination $pkg
}
$manifestHash = (Get-FileHash -LiteralPath (Join-Path $pkg 'manifest.json')).Hash.ToLowerInvariant()
$template = Get-Content -Raw -LiteralPath (Join-Path $PSScriptRoot 'installation/adapter-install.template.json')
$envelope = Join-Path $bundle 'adapter-install.json'
$template.Replace('BUILD_GENERATED_MANIFEST_SHA256', $manifestHash) | Set-Content -LiteralPath $envelope -Encoding utf8NoBOM
$choice = Join-Path $root 'choice.json'
@{installationDigest=(Get-FileHash -LiteralPath $envelope).Hash.ToLowerInvariant(); appCredentials=@()} |
    ConvertTo-Json | Set-Content -LiteralPath $choice -Encoding utf8NoBOM
$runner = Join-Path $root 'test.exe'
Copy-Item -LiteralPath $test -Destination $runner
foreach ($name in 'bgx-adapter-v2.exe','adapter-sdk-v2') {
    Copy-Item -LiteralPath (Join-Path $runtime $name) -Destination $root -Recurse
}
$proc = [Diagnostics.ProcessStartInfo]::new()
$proc.UseShellExecute = $false
$proc.WorkingDirectory = $root
$proc.FileName = $runner
$proc.Arguments = '--exact comfyui::workflow::adapter_install::tests::packaged_sdk_install_finishes_membership_in_isolated_data --ignored --nocapture'
$proc.RedirectStandardOutput = $true
foreach ($name in 'APPDATA','LOCALAPPDATA','TEMP','TMP') {
    $proc.Environment[$name] = (New-Item -ItemType Directory -Path (Join-Path $root $name)).FullName
}
$proc.Environment.Remove('BGX_ADAPTER_INSTALL_TEST_WORKFLOW') | Out-Null
$proc.Environment['BGX_ADAPTER_INSTALL_TEST_PACKAGE'] = $bundle
$proc.Environment['BGX_ADAPTER_INSTALL_TEST_HOST_CONFIG'] = $choice
$child = [Diagnostics.Process]::Start($proc)
$report = $child.StandardOutput.ReadToEnd()
$child.WaitForExit()
Write-Output $report
if ($child.ExitCode -ne 0 -or $report -notmatch 'test result: ok\. 1 passed; 0 failed') {
    throw 'The isolated installation test did not pass'
}
Write-Output "Validated $($manifest.pluginId) $($manifest.version) in $root"
