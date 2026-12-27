#Requires -Version 7.2
<#
.SYNOPSIS
Run the complete native core suite in smaller Windows test executables.
#>
[CmdletBinding()]
param([Parameter(Mandatory)][ValidateSet('release','guard')][string]$Mode)
$ErrorActionPreference = 'Stop'

# On Windows, Blood 0.0.23 can fail to start a large cohort.exe (EIO).
# Keep both native modes and the same tag selection. Check names, including
# duplicates, against the entire package before starting any batch.
function Get-TestNames([string[]]$Targets) {
    $result = & blood test @Targets --skip-tag vm --list
    if ($LASTEXITCODE) { throw "Cannot list Blood tests for $Targets" }
    $names = @($result -cmatch '^ad_core\.')
    if (!$names.Count -or $result[-1] -cnotmatch '^ok listed=(\d+) ' -or
        $names.Count -ne [int]$Matches[1]) {
        throw "Incomplete Blood test listing for $Targets"
    }
    $names
}

Push-Location "$PSScriptRoot/../core"
try {
    $groups = @(
        @('accessories', 'weights'),
        @('garments'),
        @('fitting', 'animation'),
        @('geometry', 'interchange'),
        @('documents', 'editor', 'studio'),
        @('abi_tests.blood', 'unreal', 'viewport')
    )
    $all = @(Get-TestNames @())
    $batched = @(foreach ($group in $groups) { Get-TestNames $group })
    $difference = Compare-Object $all $batched -CaseSensitive
    if ($difference) { throw "Native test selection differs from the package. $($difference.InputObject)" }

    foreach ($group in $groups) {
        Write-Output "Running $Mode tests in $group"
        & blood test @group --engine native "--$Mode" --skip-tag vm
        if ($LASTEXITCODE) { throw "Blood $Mode tests failed in $group" }
    }
    Write-Output "Verified $($all.Count) native $Mode tests."
} finally {
    Pop-Location
}
