#Requires -Version 7.2
<#
.SYNOPSIS
Compare transfer results, sleeve weights, fit inspection and local selection with a trusted Rust build.
.DESCRIPTION
Compiles the candidate adapters in a temporary directory. Both versions use
the same release build of glam. The reference checkout remains untouched.
Supply -ReferenceSource to compare the private armhole solvers before any
weight reduction and to compare the actual placement, local fit selection
and layer inspection loops, using the same mesh and topology in both versions.
.EXAMPLE
cargo +1.97.0 build --manifest-path ../reference/Cargo.toml --release --locked --target x86_64-pc-windows-msvc -p ad-domain -p ad-geometry -p ad-motion --target-dir ./target/reference
./tests/differential/Test-Motion.ps1 -ReferenceTarget ./target/reference -ReferenceSource ../reference
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)] [ValidateNotNullOrEmpty()] [string]$ReferenceTarget,
    [ValidateNotNullOrEmpty()] [string]$CoreDir = (Join-Path $PSScriptRoot '../../target/link'),
    [ValidateNotNullOrEmpty()] [string]$ReferenceSource
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
function Get-ReviewSection([string]$Code, [string]$First, [string]$After) {
    $from = $Code.IndexOf($First, [StringComparison]::Ordinal)
    if ($from -lt 0) { throw "Cannot find inspection section starting with $First" }
    $to = $Code.IndexOf($After, $from + $First.Length, [StringComparison]::Ordinal)
    if ($to -lt 0) { throw "Cannot find end of $First before $After" }
    $Code.Substring($from, $to - $from)
}

function Write-ReviewSource([string]$Root, [string]$Destination) {
    $studio = Join-Path $Root 'apps/assdrip/src/studio'
    $fit = [IO.File]::ReadAllText("$studio/fit_check.rs").Replace("`r",'')
    $contour = [IO.File]::ReadAllText("$studio/contour.rs").Replace("`r",'')
    $stack = [IO.File]::ReadAllText("$studio/stack_check.rs").Replace("`r",'')
    $old = $fit.Contains('let mut gaps = vec![None;')
    $code = @(
        if ($old) { 'use ad_geometry::triangle;' }
        else { 'use ad_domain::kernel::fit::selection;' }
        'mod contour { use super::{ad_geometry,AtomicBool,Result,author};'
        $start = if ($old) { 'pub(super) fn sample_into<' } else { 'pub(super) fn sample_batches<' }
        Get-ReviewSection $contour $start '/// Slide a solved shape'
        '}'
        Get-ReviewSection $fit 'pub(super) struct Review' '#[tauri::command]'
        'fn check(body: &Body, meshes: &[Arc<Mesh>], stop: &AtomicBool, task: &Task) -> Result<(usize, Vec<Row>)> {'
        $block = Get-ReviewSection $stack '    let meshes = layering::outfit(' '#[cfg(test)]'
        $block.Substring($block.IndexOf("`n"))
        $fit.Substring($fit.IndexOf('#[cfg(test)]', [StringComparison]::Ordinal)).Replace('use ad_domain::{', 'use super::ad_domain::{')
    )
    [IO.File]::WriteAllText($Destination, ($code -join "`n"))
    $region = [IO.File]::ReadAllText("$Root/apps/assdrip/src/region.rs").Replace("`r",'')
    $local = @(
        if ($old) { 'use ad_geometry::Topology;' }
        else { 'use ad_domain::kernel::fit::selection;' }
        Get-ReviewSection $region "#[derive(Default)]`npub struct Region" 'impl Panel {'
    )
    $name = if ($old) { 'region_old.rs' } else { 'region_new.rs' }
    [IO.File]::WriteAllText((Join-Path (Split-Path $Destination) $name), ($local -join "`n"))
}

$target = 'x86_64-pc-windows-msvc'
$rust = (Resolve-Path -LiteralPath "$PSScriptRoot/../../native/rust").ProviderPath
$release = (Resolve-Path -LiteralPath "$ReferenceTarget/$target/release").ProviderPath
$deps = Join-Path $release 'deps'
$glam = @(Get-ChildItem -LiteralPath $deps -File -Filter 'libglam-*.rlib')
if ($glam.Count -ne 1) { throw 'Expected one glam rlib in the isolated reference target.' }
$temp = Join-Path ([IO.Path]::GetTempPath()) ('assdrip-motion-' + [guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory -Path $temp
try {
    Copy-Item -LiteralPath "$CoreDir/ad_core.dll", "$CoreDir/ad_core.lib" -Destination $temp
    Write-Output "ad_core.dll SHA256=$((Get-FileHash -LiteralPath "$temp/ad_core.dll").Hash)"
    $common = @(
        '+1.97.0', '--edition=2024', '--target', $target, '-O',
        '-L', "dependency=$deps", '-L', "dependency=$temp", '-L', "native=$temp",
        '--extern', "glam=$($glam[0].FullName)"
    )
    $dependencies = @()
    $comparison = @()
    foreach ($crate in 'domain', 'geometry', 'motion') {
        $reference = Join-Path $release "libad_$crate.rlib"
        if (-not (Test-Path -LiteralPath $reference -PathType Leaf)) {
            throw "Build ad-$crate from the trusted reference checkout first."
        }
        $candidate = Join-Path $temp "libnew_$crate.rlib"
        $compile = @(
            '--crate-name', "new_$crate", '--crate-type', 'rlib',
            "$rust/crates/ad-$crate/src/lib.rs", '-o', $candidate
        )
        if ($crate -eq 'geometry') { $compile += @('--cfg', 'feature="inspection"') }
        & rustc @common @dependencies @compile
        if ($LASTEXITCODE) { throw "Failed to build ad-$crate." }
        $dependencies += @('--extern', "ad_$crate=$candidate")
        $comparison += @('--extern', "ad_$crate=$reference", '--extern', "new_$crate=$candidate")
    }
    if ($ReferenceSource) {
        Write-ReviewSource $ReferenceSource "$temp/review_old.rs"
        Write-ReviewSource $rust "$temp/review_new.rs"
        Copy-Item -LiteralPath "$rust/differential/review.rs" -Destination $temp
        & rustc @common @comparison --test "$temp/review.rs" -o "$temp/review.exe"
        if ($LASTEXITCODE) { throw 'Failed to compile the fit and layer inspection comparison.' }
        & "$temp/review.exe" --test-threads=1 --nocapture
        if ($LASTEXITCODE) { throw "Inspection comparison failed with exit code $LASTEXITCODE." }
        $old = Join-Path $ReferenceSource 'crates/ad-motion/src/sleeves/armhole.rs'
        Copy-Item -LiteralPath $old -Destination "$temp/original.rs"
        Copy-Item -LiteralPath "$rust/crates/ad-motion/src/sleeves/armhole.rs" -Destination "$temp/candidate.rs"
        Copy-Item -LiteralPath "$rust/differential/armhole.rs" -Destination $temp
        & rustc @common @dependencies "$temp/armhole.rs" -o "$temp/armhole.exe"
        if ($LASTEXITCODE) { throw 'Failed to compile the armhole comparison.' }
        & "$temp/armhole.exe"
        if ($LASTEXITCODE) { throw "Armhole comparison failed with exit code $LASTEXITCODE." }
    }
    & rustc @common @comparison "$rust/differential/motion.rs" -o "$temp/motion.exe"
    if ($LASTEXITCODE) { throw 'Failed to compile the transfer comparison.' }
    & "$temp/motion.exe"
    if ($LASTEXITCODE) { throw "Transfer comparison failed with exit code $LASTEXITCODE." }
}
finally {
    Get-ChildItem -LiteralPath $temp -File -Filter '*.rcgu.o' | ForEach-Object {
        Remove-Item -LiteralPath $_.FullName
    }
    foreach ($name in 'review.exe', 'review.pdb', 'review.rs', 'review_old.rs', 'review_new.rs', 'region_old.rs', 'region_new.rs',
             'armhole.exe', 'armhole.pdb', 'original.rs', 'candidate.rs', 'armhole.rs',
             'motion.exe', 'motion.pdb', 'libnew_domain.rlib', 'libnew_geometry.rlib',
             'libnew_motion.rlib', 'ad_core.dll', 'ad_core.lib') {
        [IO.File]::Delete((Join-Path $temp $name))
    }
    if (Get-ChildItem -LiteralPath $temp -Force) {
        Write-Warning "Unexpected build artifacts kept in $temp"
    } else {
        [IO.Directory]::Delete($temp)
    }
}
