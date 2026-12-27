#Requires -Version 7.2
<#
.SYNOPSIS
Compares contacts, coverage, brush strokes, resizing, diagnosis, fitting, alignment, normals, topology, pose refits and self-intersections with Rust.
.DESCRIPTION
Build the trusted Rust reference and the current Blood core first. This
script compiles the candidate's actual Rust adapters outside Cargo, linking
both variants against the same release build of glam. Use an isolated
reference target to avoid ambiguity between previous dependency versions.
.PARAMETER ReferenceRoot
Trusted Rust checkout used to build ReferenceTarget. All and Resize also
compile its private bind-space motion function for direct comparison.
.PARAMETER Suite
Run all geometry comparisons by default, or select a single suite. Resize
also checks diagnosis. Timing includes the native boundary and Rust adapters.
.EXAMPLE
cargo +1.97.0 build --manifest-path ../reference/Cargo.toml --release --locked --target x86_64-pc-windows-msvc -p ad-domain -p ad-geometry --target-dir ./target/reference
./tests/differential/Test-Topology.ps1 -ReferenceTarget ./target/reference -ReferenceRoot ../reference
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)] [ValidateNotNullOrEmpty()] [string]$ReferenceTarget,
    [ValidateNotNullOrEmpty()] [string]$CoreDir = (Join-Path $PSScriptRoot '../../target/link'),
    [ValidateSet('All', 'Brush', 'Contact', 'Coverage', 'Resize', 'Refit')] [string]$Suite = 'All',
    [ValidateNotNullOrEmpty()] [string]$ReferenceRoot
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$target = 'x86_64-pc-windows-msvc'
$rust = (Resolve-Path -LiteralPath "$PSScriptRoot/../../native/rust").ProviderPath
$release = (Resolve-Path -LiteralPath "$ReferenceTarget/$target/release").ProviderPath
$deps = Join-Path $release 'deps'
$glam = @(Get-ChildItem -LiteralPath $deps -File -Filter 'libglam-*.rlib')
if ($glam.Count -ne 1) { throw 'Expected one glam rlib in the isolated reference target.' }
foreach ($name in 'libad_domain.rlib', 'libad_geometry.rlib') {
    if (-not (Test-Path -LiteralPath (Join-Path $release $name) -PathType Leaf)) {
        throw "Missing $name. Build ad-domain and ad-geometry from the reference checkout."
    }
}

$temp = Join-Path ([IO.Path]::GetTempPath()) ('assdrip-topology-' + [guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory -Path $temp
try {
    foreach ($name in 'ad_core.dll', 'ad_core.lib') {
        $source = Join-Path $CoreDir $name
        if (-not (Test-Path -LiteralPath $source -PathType Leaf)) { throw "Missing $source." }
        Copy-Item -LiteralPath $source -Destination $temp
    }
    Write-Output "ad_core.dll SHA256=$((Get-FileHash -LiteralPath "$temp/ad_core.dll").Hash)"
    $argsCommon = @(
        '+1.97.0', '--edition=2024', '--target', $target, '-O',
        '-L', "dependency=$deps", '-L', "dependency=$temp", '-L', "native=$temp",
        '--extern', "glam=$($glam[0].FullName)"
    )
    $domain = @(
        '--crate-name', 'new_domain', '--crate-type', 'rlib', '--cfg', 'garment_differential',
        "$rust/crates/ad-domain/src/lib.rs", '-o', "$temp/libnew_domain.rlib"
    )
    & rustc @argsCommon @domain
    if ($LASTEXITCODE) { throw 'Failed to build the candidate domain adapter.' }

    $geometry = @(
        '--crate-name', 'new_geometry', '--crate-type', 'rlib',
        '--extern', "ad_domain=$temp/libnew_domain.rlib",
        '--cfg', 'feature="inspection"',
        "$rust/crates/ad-geometry/src/lib.rs", '-o', "$temp/libnew_geometry.rlib"
    )
    & rustc @argsCommon @geometry
    if ($LASTEXITCODE) { throw 'Failed to build the candidate geometry adapter.' }

    # The public resize path samples the motion grid only after a failed
    # repair. Include the original private routine verbatim for direct cases.
    $motion = $null
    if ($Suite -in 'All', 'Resize') {
        if ($ReferenceRoot) {
            $code = Get-Content -Raw -LiteralPath (Join-Path $ReferenceRoot 'crates/ad-geometry/src/resize.rs')
            $start = $code.IndexOf('fn sample_motion(', [StringComparison]::Ordinal)
            if ($start -lt 0) { throw 'Reference resize motion function is missing.' }
            $end = $code.IndexOf('/// Smooth neighbours', $start, [StringComparison]::Ordinal)
            if ($end -le $start) { throw 'Cannot find the end of the reference resize motion function.' }
            $motion = Join-Path $temp 'reference-motion.rs'
            Set-Content -LiteralPath $motion -Value $code.Substring($start, $end - $start) -Encoding utf8NoBOM
        } else {
            Write-Warning 'Direct motion comparison skipped. Supply -ReferenceRoot for the private Rust solver.'
        }
    }
    $bench = @(
        if ($motion) { '--cfg', 'reference_motion' }
        '--extern', "ad_domain=$release/libad_domain.rlib",
        '--extern', "ad_geometry=$release/libad_geometry.rlib",
        '--extern', "new_domain=$temp/libnew_domain.rlib",
        '--extern', "new_geometry=$temp/libnew_geometry.rlib",
        "$rust/differential/topology.rs", '-o', "$temp/topology.exe"
    )
    $previous = $env:AD_RESIZE_REFERENCE
    try {
        if ($motion) { $env:AD_RESIZE_REFERENCE = $motion }
        & rustc @argsCommon @bench
    } finally {
        $env:AD_RESIZE_REFERENCE = $previous
    }
    if ($LASTEXITCODE) { throw 'Failed to compile the topology comparison.' }
    & "$temp/topology.exe" $Suite.ToLowerInvariant()
    if ($LASTEXITCODE) { throw "Topology comparison failed with exit code $LASTEXITCODE" }
}
finally {
    # rustc can leave these object files behind if the linker rejects a stale DLL.
    Get-ChildItem -LiteralPath $temp -File -Filter '*.rcgu.o' | ForEach-Object {
        Remove-Item -LiteralPath $_.FullName
    }
    foreach ($name in 'topology.exe', 'topology.pdb', 'reference-motion.rs', 'libnew_domain.rlib', 'libnew_geometry.rlib', 'ad_core.dll', 'ad_core.lib') {
        [IO.File]::Delete((Join-Path $temp $name))
    }
    if (Get-ChildItem -LiteralPath $temp -Force) {
        Write-Warning "Unexpected build artifacts kept in $temp"
    } else {
        [IO.Directory]::Delete($temp)
    }
}
