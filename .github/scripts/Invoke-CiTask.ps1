#Requires -Version 7.4
[CmdletBinding()]
param(
    [Parameter(Mandatory)]
    [ValidateSet(
        'ValidateWorkflows', 'ValidateScripts', 'Check', 'MsrvVersion', 'MsrvCheck', 'Test',
        'Clippy', 'Format', 'Docs', 'Minimal', 'H3Smoke', 'Latest', 'ReleaseVerify',
        'InstallChangie', 'Changelog', 'BuffaVersion', 'LinkBuffa',
        'Generated', 'Examples', 'DownloadConformance', 'Conformance',
        'InstallWasmPack', 'Wasm', 'Publish', 'ReleaseBuild',
        'ReleasePackage', 'ReleaseChecksums', 'ReleaseSign'
    )]
    [string] $Task
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '../..')).Path
Set-Location -LiteralPath $root
. (Join-Path $PSScriptRoot 'ci/Common.ps1')
. (Join-Path $PSScriptRoot 'ci/Quality.ps1')
. (Join-Path $PSScriptRoot 'ci/Integration.ps1')
. (Join-Path $PSScriptRoot 'ci/Delivery.ps1')
. (Join-Path $PSScriptRoot 'ci/SelfTest.ps1')
switch ($Task) {
    ValidateWorkflows { Invoke-CiSelfTest }
    ValidateScripts { Invoke-CiScriptLint }
    { $_ -in @('Check', 'MsrvVersion', 'MsrvCheck', 'Test', 'Clippy', 'Format', 'Docs', 'Minimal', 'H3Smoke', 'Latest', 'ReleaseVerify') } {
        Invoke-QualityTask -Task $Task
    }
    { $_ -in @('InstallChangie', 'Changelog', 'BuffaVersion', 'LinkBuffa', 'Generated', 'Examples', 'DownloadConformance', 'Conformance', 'InstallWasmPack', 'Wasm') } {
        Invoke-IntegrationTask -Task $Task
    }
    { $_ -in @('Publish', 'ReleaseBuild', 'ReleasePackage', 'ReleaseChecksums', 'ReleaseSign') } {
        Invoke-DeliveryTask -Task $Task
    }
    default { throw "Unrecognized CI task: $Task" }
}
