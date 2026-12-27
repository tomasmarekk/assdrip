#Requires -Version 7.2
<#
.SYNOPSIS
Compare project trees byte for byte and open them in both editors' storage libraries.
.DESCRIPTION
Use independent, trusted Windows release targets for the original workspace
and Build-Desktop.ps1. Each round creates fresh projects in a private directory.
-CheckpointFaces enlarges the weighted mesh. -MeasureCheckpoint also saves
the identical version again. Counters report successful host allocation and
reallocation calls, cumulative bytes and peak bytes above the initial live set.
They exclude the Blood runtime, Windows file cache and fixture construction.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)] [string]$ReferenceTarget,
    [string]$CandidateTarget = "$PSScriptRoot/../../target",
    [ValidateRange(1,128)] [int]$PayloadMiB = 1,
    [ValidateRange(1,15)] [int]$Rounds = 1,
    [ValidateRange(0,1000000)] [int]$CheckpointFaces = 0,
    [switch]$MeasureCheckpoint
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path -LiteralPath "$PSScriptRoot/../..").ProviderPath
$triple = 'x86_64-pc-windows-msvc'
$targets = @(
    (Resolve-Path -LiteralPath $ReferenceTarget).ProviderPath
    (Resolve-Path -LiteralPath $CandidateTarget).ProviderPath
)
if ($targets[0] -eq $targets[1]) { throw 'Use independent builds.' }
$parent = (Resolve-Path -LiteralPath ([IO.Path]::GetTempPath())).ProviderPath
$id = 'assdrip-projects-' + [guid]::NewGuid().ToString('N')
$temp = (New-Item -ItemType Directory -Path (Join-Path $parent $id)).FullName
function Get-ProjectFiles([string]$Directory) {
    $items = Get-ChildItem -File -Recurse -Force -LiteralPath $Directory
    foreach ($item in $items) {
        $relative = [IO.Path]::GetRelativePath($Directory, $item.FullName)
        "$relative $((Get-FileHash -LiteralPath $item.FullName).Hash)"
    }
}
try {
    foreach ($i in 0,1) {
        $target = $targets[$i]
        $release = Join-Path $target "$triple/release"
        $bin = (New-Item -ItemType Directory -Path "$temp/bin$i").FullName
        if ($i -eq 1) {
            & "$root/packaging/Copy-DesktopPair.ps1" -Release $release -Destination $bin -Pair Kernel
            Write-Output "ad_core.dll SHA256=$((Get-FileHash -LiteralPath "$bin/ad_core.dll").Hash)"
        }
        $flags = @(
            '+1.97.0','--edition=2024','--target',$triple,'-O',
            '-L',"dependency=$release/deps",'-L',"dependency=$target/release/deps",'-L',"native=$bin"
        )
        foreach ($crate in 'ad_domain','ad_interchange','ad_project') {
            $flags += @('--extern', "$crate=$release/lib$crate.rlib")
        }
        if ($MeasureCheckpoint) { $flags += @('--cfg','import_counts') }
        & rustc @flags "$root/native/rust/differential/projects.rs" -o "$bin/check.exe"
        if ($LASTEXITCODE) { throw "Failed to compile storage check $i." }
    }
    $fixtures = "$root/tests/fixtures/fixed"
    for ($run = 0; $run -lt $Rounds; $run++) {
        $elapsed = @(0L,0L)
        foreach ($j in 0,1) {
            $i = ($run + $j) % 2
            $work = (New-Item -ItemType Directory -Path "$temp/run$run-$i").FullName
            $value = @(& "$temp/bin$i/check.exe" $fixtures $work save $PayloadMiB $CheckpointFaces)
            if ($LASTEXITCODE) { throw "Save failed for side $i." }
            $elapsed[$i] = [long]$value[0]
            if ($MeasureCheckpoint) {
                if ($value.Count -ne 2) { throw 'Missing allocation results' }
                Write-Output "Round $run side $i Rust host $($value[1])"
            }
            $peer = 1 - $i
            & "$temp/bin$peer/check.exe" $fixtures $work read $PayloadMiB $CheckpointFaces
            if ($LASTEXITCODE) { throw "Reader $peer failed on output from side $i." }
        }
        $original = @(Get-ProjectFiles "$temp/run$run-0")
        $current = @(Get-ProjectFiles "$temp/run$run-1")
        if (!$original.Count -or (Compare-Object $original $current -CaseSensitive)) {
            throw 'Saved project contents differ.'
        }
        Write-Output "Round $run verified $($original.Count) files across 3 projects. Checkpoint $PayloadMiB MiB save in us, reference $($elapsed[0]), candidate $($elapsed[1])."
    }
} finally {
    if ($temp -ceq (Join-Path $parent $id) -and !(Get-Item -LiteralPath $temp).LinkType -and
        !(Get-ChildItem -LiteralPath $temp -Force -Recurse -Attributes ReparsePoint)) {
        Remove-Item -LiteralPath $temp -Recurse -Force
    }
}
