#Requires -Version 7.2
<#
.SYNOPSIS
Count Rust allocator requests and Blood heap events for paired in-memory operations.
.DESCRIPTION
Build a trusted reference with the locked release dependencies first. Compile
both source trees with identical flags, sharing those dependencies. Only a
private copy of the core gains a counter export. No desktop process is used.
.EXAMPLE
./tests/differential/Measure-Allocations.ps1 -ReferenceRoot $source -ReferenceTarget $ref
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)] [ValidateNotNullOrEmpty()] [string]$ReferenceRoot,
    [Parameter(Mandatory)] [ValidateNotNullOrEmpty()] [string]$ReferenceTarget
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path -LiteralPath "$PSScriptRoot/../..").ProviderPath
$rust = Join-Path $root 'native/rust'
$original = (Resolve-Path -LiteralPath $ReferenceRoot).ProviderPath
if ($original -eq $rust) { throw 'Use an independent reference checkout.' }
$target = (Resolve-Path -LiteralPath $ReferenceTarget).ProviderPath
$triple = 'x86_64-pc-windows-msvc'
$deps = Join-Path $target "$triple/release/deps"
$external = @{}
foreach ($name in 'glam', 'serde', 'serde_json', 'sha2', 'jsonschema', 'same_file') {
    $files = @(Get-ChildItem -LiteralPath $deps -File -Filter "lib$name-*.rlib")
    if ($files.Count -ne 1) { throw "Expected one release $name library in the isolated reference target." }
    $external[$name] = "$name=$($files[0].FullName)"
}

$id = [guid]::NewGuid().ToString('N')
$temp = Join-Path ([IO.Path]::GetTempPath()) "assdrip-allocations-$id"
if (Test-Path -LiteralPath $temp) { throw 'Expected an unused probe directory.' }
Copy-Item -LiteralPath "$root/core" -Destination $temp -Recurse -Filter '*.blood'
try {
    Copy-Item -LiteralPath "$root/core/package.lock", "$root/core/stop.c" -Destination $temp
    $package = Join-Path $temp 'package.blood'
    $manifest = [IO.File]::ReadAllText($package)
    [IO.File]::WriteAllText($package, $manifest.Replace('symbols: [', 'symbols: ["ad_allocation_probe",'))
    # A nonzero request is a positive control for the per-thread counter.
    @'
namespace ad_core
@export("ad_allocation_probe")
pub fn allocation_probe(n: u64) -> u64 {
    if n > 0 {
        let v = std.Vec.with_capacity<u8>(n)
        v.push(3)
        assert v[0] == 3
    }
    std.perf.heap_allocs()
}
'@ | Set-Content -LiteralPath "$temp/allocation_probe.blood" -Encoding utf8NoBOM
    Push-Location -LiteralPath $temp
    try {
        & blood --slot "alloc$id" build ad_core --release --emit cdylib --emit-header ad_core.h -o ad_core.dll
        if ($LASTEXITCODE) { throw 'Failed to build the isolated Blood core with allocation counters.' }
    } finally { Pop-Location }
    Write-Output "Measurement DLL SHA256=$((Get-FileHash -LiteralPath "$temp/ad_core.dll").Hash)"
    $common = @(
        '+1.97.0', '--edition=2024', '--target', $triple, '-O', '-C', 'overflow-checks=yes',
        '-L', "dependency=$deps", '-L', "dependency=$target/release/deps",
        '-L', "dependency=$temp", '-L', "native=$temp", '--extern', $external.glam
    )
    $harness = @("$rust/differential/allocations.rs", '-o', "$temp/allocations.exe")
    $motion = @('--cfg', 'allocation_counts', "$rust/differential/motion.rs", '-o', "$temp/motion.exe")
    foreach ($side in 'old', 'new') {
        $src = if ($side -eq 'old') { $original } else { $rust }
        foreach ($module in 'domain', 'geometry', 'interchange', 'motion') {
            $name = "${side}_$module"
            $output = "$temp/lib$name.rlib"
            $argsLib = @('--crate-name', $name, '--crate-type', 'rlib', "$src/crates/ad-$module/src/lib.rs", '-o', $output)
            if ($side -eq 'new' -and $module -eq 'domain') { $argsLib += @('--cfg', 'garment_differential') }
            if ($side -eq 'new' -and $module -eq 'geometry') { $argsLib += @('--cfg', 'feature="inspection"') }
            if ($module -ne 'domain') { $argsLib += @('--extern', "ad_domain=$temp/lib${side}_domain.rlib") }
            if ($module -eq 'motion') { $argsLib += @('--extern', "ad_geometry=$temp/lib${side}_geometry.rlib") }
            if ($module -eq 'interchange') {
                foreach ($dep in 'serde', 'serde_json', 'sha2', 'jsonschema', 'same_file') {
                    $argsLib += @('--extern', $external[$dep])
                }
            }
            & rustc @common @argsLib
            if ($LASTEXITCODE) { throw "Failed to compile $name." }
            if ($module -ne 'motion') { $harness += @('--extern', "$name=$output") }
            if ($module -ne 'interchange') {
                $alias = if ($side -eq 'old') { "ad_$module" } else { $name }
                $motion += @('--extern', "$alias=$output")
            }
        }
        # Both history implementations depend only on their own domain
        # types, glam and serde. Avoid pulling in the Windows UI for this test.
        $edit = "$temp/lib${side}_edit.rlib"
        & rustc @common --crate-type rlib --crate-name "${side}_edit" "$src/crates/ad-project/src/edit.rs" `
            --extern "ad_domain=$temp/lib${side}_domain.rlib" --extern $external.serde -o $edit
        if ($LASTEXITCODE) { throw "Failed to compile $side placement history." }
        $harness += @('--extern', "${side}_edit=$edit")
    }
    & rustc @common @harness
    if ($LASTEXITCODE) { throw 'Failed to compile the measurement harness.' }
    $results = @(& "$temp/allocations.exe" "$root/tests/fixtures/fixed/data" 2>&1)
    if ($LASTEXITCODE -or $results.Count -ne 16 -or ($results -match 'using Rust fallback|scalar preview')) {
        throw "Measurement failed or used a fallback. $results"
    }
    $results
    & rustc @common @motion
    if ($LASTEXITCODE) { throw 'Failed to compile the transfer measurement harness.' }
    $transfers = @(& "$temp/motion.exe" --allocations 2>&1)
    if ($LASTEXITCODE -or $transfers.Count -ne 3 -or ($transfers -match 'using Rust fallback')) {
        throw "Transfer measurement failed or used a fallback. $transfers"
    }
    $transfers
} finally {
    # Only the new private directory contains copies and compiler outputs.
    Get-ChildItem -LiteralPath $temp -Recurse -File -Force | ForEach-Object { [IO.File]::Delete($_.FullName) }
    Get-ChildItem -LiteralPath $temp -Recurse -Directory | Sort-Object FullName -Descending |
        ForEach-Object { [IO.Directory]::Delete($_.FullName) }
    [IO.Directory]::Delete($temp)
}
