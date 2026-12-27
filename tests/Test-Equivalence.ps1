#Requires -Version 7.2
<#
.SYNOPSIS
Run the desktop and kernel comparisons against a separate, trusted Rust checkout.
.DESCRIPTION
Both releases must already be built. The check compiles and executes code
from the reference checkout. Give the candidate and reference separate
target directories. The viewport check requires a hardware DX12 adapter.
.EXAMPLE
./tests/Test-Equivalence.ps1 -ReferenceRoot $source -ReferenceTarget $ref
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)] [string]$ReferenceRoot,
    [Parameter(Mandatory)] [string]$ReferenceTarget,
    [string]$CandidateTarget = "$PSScriptRoot/../target",
    [string]$Garment,
    [string]$GroomFile,
    [string]$Capture
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path -LiteralPath "$PSScriptRoot/..").ProviderPath
$source = (Resolve-Path -LiteralPath $ReferenceRoot).ProviderPath
$ref = (Resolve-Path -LiteralPath $ReferenceTarget).ProviderPath
$target = (Resolve-Path -LiteralPath $CandidateTarget).ProviderPath
if ($root -eq $source -or $ref -eq $target) {
    throw 'The reference and candidate need separate sources and build directories.'
}
$core = Join-Path $target 'x86_64-pc-windows-msvc/release'
& "$PSScriptRoot/Test-DesktopPair.ps1" -Release $core
& "$PSScriptRoot/Test-KernelABI.ps1" -Header "$core/ad_core.h" -CheckLayoutMacro

# Bind only the inputs the specific comparison accepts. This also supplies
# optional reference sources for additional motion and weight checks.
$inputs = @{
    ReferenceRoot = $source
    ReferenceSource = $source
    ReferenceTarget = $ref
    CandidateRoot = $root
    CandidateTarget = $target
    CoreDir = $core
}
if ($Garment) { $inputs.Garment = (Resolve-Path -LiteralPath $Garment).ProviderPath }
if ($GroomFile) { $inputs.GroomFile = (Resolve-Path -LiteralPath $GroomFile).ProviderPath }
if ($Capture) { $inputs.Capture = (Resolve-Path -LiteralPath $Capture).ProviderPath }
$suites = @(
    'Preview', 'Import', 'Binary', 'Topology', 'Deform', 'Weights', 'Motion', 'Refine',
    'Projects', 'Garment', 'Dress', 'Arms', 'Gizmo', 'Outfits', 'Viewport', 'Appearance', 'BodyPreview', 'Fbx'
)
foreach ($suite in $suites) {
    $script = Get-Command "$PSScriptRoot/differential/Test-$suite.ps1" -CommandType ExternalScript
    $params = @{}
    foreach ($key in $inputs.Keys) {
        if ($script.Parameters.ContainsKey($key)) { $params[$key] = $inputs[$key] }
    }
    Write-Output "Running $suite"
    & $script @params
    if ($LASTEXITCODE) { throw "$suite failed with exit code $LASTEXITCODE" }
}
Write-Output "All $($suites.Count) comparisons passed."
