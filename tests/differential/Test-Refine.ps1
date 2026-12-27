#Requires -Version 7.2
<#
.SYNOPSIS
Compare local corrections, motion scans, weight proposals and hem relief with Rust.
.DESCRIPTION
Compiles the two checkouts' private refinement routines in a temporary directory.
Only the editor shell is replaced by a common synthetic fixture. Both versions use
the same release build of glam. The reference checkout remains untouched.
-MeasureAllocations reports Rust allocations, reallocations, cumulative bytes
and additional live peak over one full case. Excludes DLL and OS allocations.
.EXAMPLE
cargo +1.97.0 build --manifest-path ../reference/Cargo.toml --release --locked --target x86_64-pc-windows-msvc -p ad-domain -p ad-geometry -p ad-motion --target-dir ./target/reference
./tests/differential/Test-Refine.ps1 -ReferenceSource ../reference -ReferenceTarget ./target/reference
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)] [ValidateNotNullOrEmpty()] [string]$ReferenceSource,
    [Parameter(Mandatory)] [ValidateNotNullOrEmpty()] [string]$ReferenceTarget,
    [ValidateNotNullOrEmpty()] [string]$CoreDir = (Join-Path $PSScriptRoot '../../target/link'),
    [switch]$MeasureAllocations
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$target = 'x86_64-pc-windows-msvc'
$rust = (Resolve-Path -LiteralPath "$PSScriptRoot/../../native/rust").ProviderPath
$release = (Resolve-Path -LiteralPath "$ReferenceTarget/$target/release").ProviderPath
$deps = Join-Path $release 'deps'
$glam = @(Get-ChildItem -LiteralPath $deps -File -Filter 'libglam-*.rlib')
if ($glam.Count -ne 1) { throw 'Expected one glam rlib in the isolated reference target.' }
$temp = Join-Path ([IO.Path]::GetTempPath()) ('assdrip-refine-' + [guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory -Path $temp
try {
    Copy-Item -LiteralPath "$CoreDir/ad_core.dll", "$CoreDir/ad_core.lib" -Destination $temp
    Write-Output "ad_core.dll SHA256=$((Get-FileHash -LiteralPath "$temp/ad_core.dll").Hash)"
    Copy-Item -LiteralPath "$rust/differential/refine.rs" -Destination $temp
    $fixture = Get-Content -Raw -LiteralPath "$rust/differential/refine_fixture.rs"
    foreach ($side in 'reference','candidate') {
        $base = if ($side -eq 'candidate') { $rust } else { $ReferenceSource }
        $app = Join-Path $base 'apps/assdrip/src'
        $src = Get-Content -Raw -LiteralPath "$app/refine.rs"
        if ($side -eq 'candidate') {
            # Include the same gradient fixture used by the application's unit test.
            $src = $src -replace '(?m)^#\[cfg\(test\)\]\r?\nfn bind_gradients\(', 'pub(super) fn bind_gradients('
        }
        $end = $src.IndexOf('pub fn cli(', [StringComparison]::Ordinal)
        if ($end -le 0) { throw "Cannot locate the $side refinement module." }
        $dir = Join-Path $temp $side
        $null = New-Item -ItemType Directory -Path "$dir/refine/patch"
        Set-Content -LiteralPath "$dir/refine.rs" -Encoding utf8NoBOM -Value ($src.Substring(0,$end) + "`nmod relief;`n" + $fixture)
        Copy-Item -LiteralPath "$app/refine/patch.rs" -Destination "$dir/refine"
        # The private module is now nested one level deeper on each side.
        $weights = Get-Content -Raw -LiteralPath "$app/refine/patch/weights.rs"
        $weights = $weights.Replace('pub(in crate::refine)', 'pub(in super::super)')
        Set-Content -LiteralPath "$dir/refine/patch/weights.rs" -Encoding utf8NoBOM -Value $weights
        $relief = Get-Content -Raw -LiteralPath "$app/studio/contour/relief.rs"
        $relief = $relief.Replace('pub(in crate::studio)', 'pub(super)')
        Set-Content -LiteralPath "$dir/refine/relief.rs" -Encoding utf8NoBOM -Value $relief
    }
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
        $comparison += @('--extern', "old_$crate=$reference", '--extern', "new_$crate=$candidate")
    }
    if ($MeasureAllocations) {
        Copy-Item -LiteralPath "$rust/differential/meter.rs" -Destination $temp
        $comparison += @('--cfg', 'import_counts')
    }
    & rustc @common @comparison "$temp/refine.rs" -o "$temp/refine.exe"
    if ($LASTEXITCODE) { throw 'Failed to compile the refinement comparison.' }
    & "$temp/refine.exe"
    if ($LASTEXITCODE) { throw "Refinement comparison failed with exit code $LASTEXITCODE." }
}
finally {
    Get-ChildItem -LiteralPath $temp -File -Filter '*.rcgu.o' | ForEach-Object {
        Remove-Item -LiteralPath $_.FullName
    }
    foreach ($side in 'reference','candidate') {
        $dir = Join-Path $temp $side
        foreach ($file in 'refine/patch/weights.rs','refine/patch.rs','refine/relief.rs','refine.rs') {
            [IO.File]::Delete((Join-Path $dir $file))
        }
        foreach ($folder in "$dir/refine/patch", "$dir/refine", $dir) {
            if ([IO.Directory]::Exists($folder) -and -not (Get-ChildItem -LiteralPath $folder -Force)) {
                [IO.Directory]::Delete($folder)
            }
        }
    }
    foreach ($name in 'refine.rs', 'meter.rs', 'refine.exe', 'refine.pdb', 'libnew_domain.rlib', 'libnew_geometry.rlib',
             'libnew_motion.rlib', 'ad_core.dll', 'ad_core.lib') {
        [IO.File]::Delete((Join-Path $temp $name))
    }
    if (Get-ChildItem -LiteralPath $temp -Force) {
        Write-Warning "Unexpected build artifacts kept in $temp"
    } else {
        [IO.Directory]::Delete($temp)
    }
}
