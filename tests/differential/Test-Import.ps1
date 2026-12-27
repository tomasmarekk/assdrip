#Requires -Version 7.2
<#
.SYNOPSIS
Compare OBJ, MTL, glTF, GLB and reference FBX imports, working copies and mesh detail reduction in independent Windows release builds.
.DESCRIPTION
Use two trusted target directories built with Rust 1.97.0. Build the candidate
using Build-Desktop.ps1. The script runs both copies of ad-import against the
same deterministic inputs and compares one result per case in source order.
The detail fixtures compare material groups, draw order, compacted fitted
meshes, all UV sets, skin rows, pinned fabric and rejection diagnostics.
The editor FBX cases cover repeated clusters, tiny weights, invalid rows and cancellation.
.PARAMETER MeasureGlb
Also measure a one-triangle GLB with a 48 MiB BIN chunk. Report Rust allocator
requests and peak live Rust bytes above the prebuilt input in a fresh process
per build. These counters exclude DLL allocations and allocator overhead.
.PARAMETER MeasureObj
Compare geometry and corner provenance for a 250,000-triangle grid and
report host allocations and spare face, corner and provenance capacity.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)] [string]$ReferenceTarget,
    [Parameter(Mandatory)] [string]$CandidateTarget,
    [switch]$MeasureGlb,
    [switch]$MeasureObj
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path -LiteralPath "$PSScriptRoot/../..").ProviderPath
$triple = 'x86_64-pc-windows-msvc'
$reference = (Resolve-Path -LiteralPath $ReferenceTarget).ProviderPath
$candidate = (Resolve-Path -LiteralPath $CandidateTarget).ProviderPath
if ($candidate -eq $reference) { throw 'Use separate reference and candidate targets.' }
$temp = Join-Path ([IO.Path]::GetTempPath()) ('assdrip-import-' + [guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory -Path $temp
try {
    & "$root/packaging/Copy-DesktopPair.ps1" -Release "$candidate/$triple/release" -Destination $temp -Pair Kernel
    Write-Output "ad_core.dll SHA256=$((Get-FileHash -LiteralPath "$temp/ad_core.dll").Hash)"
    $runs = @{}
    $meshes = @{}
    $grids = @{}
    foreach ($target in $reference, $candidate) {
        $release = Join-Path $target "$triple/release"
        $flags = @(
            '+1.97.0', '--edition=2024', '-O', '--target', $triple,
            '-L', "dependency=$release/deps", '-L', "dependency=$target/release/deps",
            '-L', "native=$temp", '--extern', "ad_import=$release/libad_import.rlib",
            '--extern', "ad_domain=$release/libad_domain.rlib",
            '--extern', "ad_interchange=$release/libad_interchange.rlib"
        )
        if ($MeasureGlb -or $MeasureObj) { $flags += @('--cfg', 'import_counts') }
        & rustc @flags "$root/native/rust/differential/import.rs" -o "$temp/import.exe"
        if ($LASTEXITCODE) { throw "Failed to compile the import comparison against $target." }
        $runs[$target] = @(& "$temp/import.exe" "$root/tests/fixtures")
        if ($LASTEXITCODE -or $runs[$target].Count -lt 7) { throw "Import comparison failed against $target." }
        if ($MeasureObj) {
            $grid = @(& "$temp/import.exe" --obj-memory)
            if ($LASTEXITCODE -or $grid.Count -ne 2) { throw "OBJ measurement failed against $target." }
            $grids[$target] = $grid[0]
            $label = if ($target -eq $reference) { 'Reference' } else { 'Candidate' }
            Write-Output "$label $($grid[1])"
        }
        if ($MeasureGlb) {
            $memory = @(& "$temp/import.exe" --glb-memory)
            if ($LASTEXITCODE -or $memory.Count -ne 2) { throw "GLB measurement failed against $target." }
            $meshes[$target] = $memory[0]
            $label = if ($target -eq $reference) { 'Reference' } else { 'Candidate' }
            Write-Output "$label $($memory[1])"
        }
    }
    if ($MeasureObj -and $grids[$candidate] -cne $grids[$reference]) {
        throw 'The OBJ grid produced different geometry or provenance.'
    }
    if ($MeasureGlb -and $meshes[$candidate] -cne $meshes[$reference]) {
        throw 'The 48 MiB GLB produced a different mesh.'
    }
    $expected = $runs[$reference]
    $actual = $runs[$candidate]
    if ($expected.Count -ne $actual.Count) { throw 'Different number of import results.' }
    for ($i = 0; $i -lt $expected.Count; $i++) {
        if (![string]::Equals($expected[$i], $actual[$i], [StringComparison]::Ordinal)) {
            throw "Import mismatch at result $i. Reference '$($expected[$i])', candidate '$($actual[$i])'."
        }
    }
    Write-Output "Import comparison passed. $($actual[-7..-1] -join ' | ')"
} finally {
    foreach ($name in 'import.exe', 'import.pdb', 'ad_core.dll', 'ad_core.lib') {
        [IO.File]::Delete((Join-Path $temp $name))
    }
    [IO.Directory]::Delete($temp)
}
