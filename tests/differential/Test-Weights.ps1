#Requires -Version 7.2
<#
.SYNOPSIS
Compares skin weights, brush strokes and multi-pass smoothing on Windows.
.DESCRIPTION
Supply a trusted Rust reference source tree and matching release target.
The test compiles the original private functions in a temporary directory.
Neither checkout is changed. Build the current Blood core first.
.EXAMPLE
cargo +1.97.0 build --manifest-path ../reference/Cargo.toml --release --locked --target x86_64-pc-windows-msvc -p ad-domain -p ad-geometry --target-dir ./target/reference
./tests/differential/Test-Weights.ps1 -ReferenceSource ../reference -ReferenceTarget ./target/reference
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$ReferenceSource,
    [Parameter(Mandatory)][string]$ReferenceTarget,
    [string]$CoreDir = "$PSScriptRoot/../../target/link"
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path -LiteralPath "$PSScriptRoot/../..").Path
$triple = 'x86_64-pc-windows-msvc'
$release = (Resolve-Path -LiteralPath "$ReferenceTarget/$triple/release").Path
$deps = Join-Path $release 'deps'
$glam = @(Get-ChildItem -LiteralPath $deps -Filter 'libglam-*.rlib' -File)
if ($glam.Count -ne 1) { throw 'Expected one glam rlib in the isolated reference build.' }
$motion = Join-Path $ReferenceSource 'crates/ad-motion/src'
$source = Get-Content -Raw -LiteralPath "$motion/lib.rs"
$smooth = Get-Content -Raw -LiteralPath "$ReferenceSource/apps/assdrip/src/smooth.rs"
$brushes = Get-Content -Raw -LiteralPath "$ReferenceSource/apps/assdrip/src/brushes.rs"
function Get-ReferencePart([string]$Text, [string]$First, [string]$Stop) {
    $start = $Text.IndexOf($First, [StringComparison]::Ordinal)
    if ($start -lt 0) { throw "Original expression missing at '$First'." }
    $end = $Text.IndexOf($Stop, $start, [StringComparison]::Ordinal)
    if ($end -le $start) { throw "Original expression missing before '$Stop'." }
    $Text.Substring($start, $end - $start)
}
# The reference application has no library target. Keep the original inner
# loops from its private editor routines, without building or running a GUI.
$parts = @{
    'budget.rs' = @(
        Get-ReferencePart $source 'pub fn sample(' 'fn interpolate('
        Get-ReferencePart $smooth 'fn near_folds(' 'pub fn propose('
        Get-ReferencePart $brushes 'fn weight_at(' 'fn paint('
    ) -join "`n"
    'selection.rs' = "{`n" + (Get-ReferencePart $smooth 'let mut factors = ' 'let before = ') + "factors`n}"
    'delta.rs' = "{`n" + (Get-ReferencePart $smooth 'let mut changed = ' 'if changed == 0') + "(changed, worst, peak)`n}"
    'rigid.rs' = "{`n" + (Get-ReferencePart $brushes 'let selected = part.as_ref().unwrap_or(&layout.frozen);' 'if !changed && changes.is_empty()') + "(selected, movement, changed, changes, locks)`n}"
    'stroke.rs' = "{`n" + (Get-ReferencePart $brushes 'let bone = BoneId(b.bone as u32);' 'if changes.is_empty()') + "changes`n}"
}
$scratch = Join-Path ([IO.Path]::GetTempPath()) ('assdrip-weights-' + [guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory -Path $scratch
try {
    foreach ($name in $parts.Keys) {
        Set-Content -LiteralPath "$scratch/$name" -Value $parts[$name] -Encoding utf8NoBOM
    }
    Copy-Item -LiteralPath "$motion/paint.rs", "$root/native/rust/differential/weights.rs",
        "$CoreDir/ad_core.dll", "$CoreDir/ad_core.lib" -Destination $scratch
    Write-Output "ad_core.dll SHA256=$((Get-FileHash -LiteralPath "$scratch/ad_core.dll").Hash)"
    $flags = @('--edition=2024', '-O', '--target', $triple, '-L', "dependency=$deps",
        '-L', "native=$scratch", '--extern', "glam=$($glam[0].FullName)")
    & rustc +1.97.0 @flags --crate-type rlib --crate-name new_domain `
        "$root/native/rust/crates/ad-domain/src/lib.rs" -o "$scratch/libnew_domain.rlib"
    if ($LASTEXITCODE) { throw 'Failed to build the candidate weight adapter.' }
    & rustc +1.97.0 @flags --extern "ad_domain=$scratch/libnew_domain.rlib" `
        --extern "ad_geometry=$release/libad_geometry.rlib" --extern "old_domain=$release/libad_domain.rlib" `
        "$scratch/weights.rs" -o "$scratch/weights.exe"
    if ($LASTEXITCODE) { throw 'Failed to build the differential test.' }
    & "$scratch/weights.exe"
    if ($LASTEXITCODE) { throw 'Weight comparison failed.' }
} finally {
    Get-ChildItem -LiteralPath $scratch -File -Filter '*.rcgu.o' | ForEach-Object {
        Remove-Item -LiteralPath $_.FullName
    }
    foreach ($name in @('weights.exe','weights.pdb','weights.rs','paint.rs','libnew_domain.rlib','ad_core.dll','ad_core.lib') + $parts.Keys) {
        [IO.File]::Delete((Join-Path $scratch $name))
    }
    if (Get-ChildItem -LiteralPath $scratch -Force) {
        Write-Warning "Unexpected build artifacts kept in $scratch"
    } else {
        [IO.Directory]::Delete($scratch)
    }
}
