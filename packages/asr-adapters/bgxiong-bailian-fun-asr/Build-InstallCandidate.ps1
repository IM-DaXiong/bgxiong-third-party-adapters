param(
    [Parameter(Mandatory = $true)][string]$SdkBuild
)
& (Join-Path $PSScriptRoot '../Build-InstallCandidate.ps1') -Project $PSScriptRoot -SdkBuild $SdkBuild
