#Requires -Version 7.2
<#
.SYNOPSIS
Compare source orientation, mixed coordinate frames, fastenings, sleeves, full suits, fingerless gloves, wrist cuts and recovery with a trusted Rust checkout.
.DESCRIPTION
Compiles the actual private solver functions from both checkouts in temporary
modules. The fixtures supply positions, rigs and settings directly, without
loading documents or creating windows. No source tree is changed. The tests
include the new domain and geometry adapters and the optimized Blood DLL.
Recovery uses identical supplied trial meshes to compare selection, rejection,
transfer probes and cancellation separately from candidate generation.
.EXAMPLE
cargo +1.97.0 build --manifest-path ../reference/Cargo.toml --release --locked --target x86_64-pc-windows-msvc -p ad-domain -p ad-geometry --target-dir ./target/reference
./tests/differential/Test-Arms.ps1 -ReferenceRoot ../reference -ReferenceTarget ./target/reference
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)] [ValidateNotNullOrEmpty()] [string]$ReferenceRoot,
    [Parameter(Mandatory)] [ValidateNotNullOrEmpty()] [string]$ReferenceTarget,
    [ValidateNotNullOrEmpty()] [string]$CoreDir = (Join-Path $PSScriptRoot '../../target/link')
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

function Get-SolverSection([string]$Code, [string]$Start, [string]$After) {
    $from = $Code.IndexOf($Start, [StringComparison]::Ordinal)
    if ($from -lt 0) { throw "Cannot find solver section starting with $Start" }
    $to = $Code.IndexOf($After, $from, [StringComparison]::Ordinal)
    if ($to -lt 0) { throw "Cannot find end of $Start before $After" }
    $Code.Substring($from, $to - $from)
}

function Get-SolverFunction([string]$Code, [string]$Name) {
    (Get-SolverSection $Code "fn $Name(" "`n}") + "`n}`n"
}

function Read-StudioSource([string]$Folder, [string]$Name) {
    [IO.File]::ReadAllText((Join-Path $Folder "$Name.rs")).Replace("`r", '')
}

# Keep the implementations as found on disk, including their private helpers.
# Include just the computational sections and skip the editor and disk I/O.
function Write-SolverSources([string]$Root, [string]$Destination, [bool]$Candidate) {
    $studio = Join-Path $Root 'apps/assdrip/src/studio'
    $contour = Read-StudioSource $studio 'contour'
    $pattern = Read-StudioSource $studio 'pattern'
    $retention = Read-StudioSource $studio 'pattern/retention'
    $skirt = Read-StudioSource $studio 'pattern/skirt'
    $arms = Read-StudioSource $studio 'pattern/arms'
    $ground = Read-StudioSource $studio 'pattern/arms/ground'
    $frames = Read-StudioSource $studio 'pattern/arms/frames'
    $dropped = Read-StudioSource $studio 'pattern/arms/dropped'
    $fastening = Read-StudioSource $studio 'pattern/fastening'
    $hanging = Read-StudioSource $studio 'pattern/arms/hanging'
    $ensemble = Read-StudioSource $studio 'pattern/arms/ensemble'
    $fingerless = Read-StudioSource $studio 'pattern/arms/ensemble/fingerless'
    $cuff = Read-StudioSource $studio 'accessory/gloves/cuff'
    $modules = @{
        contour = @(
            if (!$Candidate) { 'use std::collections::HashMap;' }
            if (!$Candidate) { Get-SolverFunction $contour 'root' }
            'pub(super) ' + (Get-SolverFunction $contour 'seam_parents')
            if ($Candidate) { 'pub(super) ' + (Get-SolverFunction $contour 'panels_at') }
            else { 'pub(super) ' + (Get-SolverFunction $contour 'panels_below') }
        )
        sections = @(
            Get-SolverSection $pattern 'const STEPS:' '#[derive('
            if ($Candidate) {
                Get-SolverSection $pattern 'struct Sections {' 'type Shape ='
            } else {
                Get-SolverSection $pattern 'fn smooth(' 'fn table('
                Get-SolverFunction $pattern 'lookup'
                Get-SolverSection $pattern 'fn sides(' 'struct Sleeve {'
            }
        )
        axes = @(
            if ($Candidate) {
                'use ad_domain::kernel::pattern::orientation;'
                Get-SolverSection $pattern 'impl Pattern {' '/// Operate only on a private fit.'
                'pub fn forearms(points:&[DVec3], [a,b]:[Option<[DVec3;3]>;2])->bool {
                    let p=Pattern {cut:Cut::Upper,..Default::default()};
                    let mut body=profile(0.,1.,0.1);
                    body.rig.0.clear();
                    for (suffix,sign,joints) in [("r",-1.,a),("l",1.,b)] {
                        if let Some(chain)=joints {
                            for (name,pos) in ["upperarm","lowerarm","hand"].into_iter().zip(chain) {
                                let bind=DMat4::from_translation(pos.with_x(pos.x*sign));
                                body.rig.0.push(Bone{name:format!("{name}_{suffix}"),parent:None,bind,inverse_bind:bind.inverse()});
                            }
                        }
                    }
                    p.transfer_route(points.len(),8,false,Some((&body,points))).unwrap().armholes!=0
                }'
            } else {
                Get-SolverFunction $arms 'covers_forearms'
                'pub fn forearms(points:&[DVec3], [a,b]:[Option<[DVec3;3]>;2])->bool {
                    covers_forearms(points, |sign| if sign<0. {a} else {b})
                }'
            }
            $end = if ($Candidate) { 'struct Sections {' } else { 'fn smooth(' }
            Get-SolverSection $pattern 'fn sideways_legs(' $end
            Get-SolverFunction $retention 'raised_sleeves'
            'pub ' + (Get-SolverFunction $retention 'extended_axis')
            # Compare positions before either solver relaxes the chest.
            if ($Candidate) {
                'use ad_domain::kernel::pattern::retention as kernel;'
            } else {
                Get-SolverFunction $retention 'chest_point'
                Get-SolverFunction $retention 'vest_frame'
            }
            'fn project(pattern: Pattern, mesh: &Mesh, src: Sections, body: Sections, trunk: Vec<Oval>, close: bool, stop: &AtomicBool) -> Result<Vec<DVec3>> {'
            $end = if ($Candidate) { '    let pull = if close' } else { '    contour::strain::limit(' }
            $trial = Get-SolverSection $retention 'fn chest_trial(' $end
            $start = if ($Candidate) { '    let trial = kernel::chest(' } else { '    let radius = mesh' }
            $trial.Substring($trial.IndexOf($start, [StringComparison]::Ordinal)).Replace('target.trunk()', '&trunk')
            'Ok(trial) }'
        )
        recovery = @(
            # Run the real quality and comparison policies with controlled
            # outcomes from the expensive alternative registration solvers.
            (Get-SolverSection $retention 'use super::*;' '// A loose end may be far').Replace('pub(in crate::studio)', 'pub(super)')
            Get-SolverFunction $retention 'compare'
            if (-not $Candidate) {
                Get-SolverFunction $retention 'recover'
            } else {
                # Keep the application unit tests with the private helpers they
                # exercise. The final JSON settings test runs in the workspace.
                Get-SolverSection $retention 'mod tests {' "    #[test]`n    fn preserve_explicit_source_direction_manual_placement_and_alternate_cut"
                '}'
            }
        )
        skirt = @(
            # The original orient() called upright() before its fallback.
            # The candidate dispatches to skirt::orient() at registration.
            if ($Candidate) {
                'use super::*;'
                'use ad_domain::kernel::pattern::skirt as kernel;'
                'pub(super) ' + (Get-SolverFunction $skirt 'orient')
                'use ad_domain::kernel::dress::Body;'
                'pub(super) ' + (Get-SolverFunction $skirt 'ranges')
            } else {
                Get-SolverSection $skirt 'use super::*;' '// Estimate the centre'
            }
        )
        helpers = @(
            Get-SolverFunction $arms 'bounds'
            Get-SolverFunction $arms 'middle'
            Get-SolverFunction $arms 'joints'
            'pub(super) ' + (Get-SolverFunction $arms 'hanging')
            if ($Candidate) {
                'use ad_domain::kernel::pattern as kernel;'
                'pub(super) ' + (Get-SolverFunction $arms 'paired')
                'pub(super) ' + (Get-SolverFunction $arms 'pattern_error').Replace('ad_interchange::Error', 'std::io::Error')
            } else {
                Get-SolverFunction $arms 'frame'
            }
        )
        ground = @(
            if ($Candidate) { 'use ad_domain::kernel::pattern::ground as kernel;' }
            'pub(super) ' + (Get-SolverFunction $ground 'islands')
        )
        frames = $frames.Substring($frames.IndexOf('use super::*;', [StringComparison]::Ordinal))
        dropped = $dropped.Substring($dropped.IndexOf('use super::*;', [StringComparison]::Ordinal))
        fastening = @(
            $fastening.Substring($fastening.IndexOf('use super::*;', [StringComparison]::Ordinal))
            if ($Candidate) {
                'impl Pattern {
                    pub(crate) fn fastening(self, mesh:&Mesh, stop:&AtomicBool)->Result<Option<Fastening>> {
                        self.detect_fastening(mesh,&self.route(mesh.positions.len())?,stop)
                    }
                }'
            }
        )
        hanging = @(
            # Only the last unit test needs the file-based profile loader.
            (Get-SolverSection $hanging 'use super::super::' 'fn two_short_cuffs_share_motion').Replace('use ad_domain::{Face, VertexId};', '') -replace '#\[test\]\s*$', ''
            '}'
        )
        ensemble = @(
            # The original sole unit test loads a document. Synthetic
            # paired soles below exercise the same branch end to end.
            $code = $ensemble.Substring($ensemble.IndexOf('use super::{', [StringComparison]::Ordinal))
            if (-not $Candidate) {
                'use super::ad_geometry;'
                $code = $code.Remove($code.IndexOf('fn match_soles_in_pairs'), $code.IndexOf('fn a_train_does_not_move') - $code.IndexOf('fn match_soles_in_pairs'))
            }
            $code.Replace('mod fingerless;', '')
        )
        fingerless = $fingerless.Substring($fingerless.IndexOf('use super::{', [StringComparison]::Ordinal))
        cuff = (Get-SolverSection $cuff 'use super::*;' '#[cfg(test)]').Replace('pub(in crate::studio::accessory)', 'pub(super)')
    }
    $null = New-Item -ItemType Directory -Path $Destination
    foreach ($item in $modules.GetEnumerator()) {
        $text = ($item.Value -join "`n").Replace('pub(in crate::studio::pattern)', 'pub(in super::super)')
        [IO.File]::WriteAllText((Join-Path $Destination "$($item.Key).rs"), $text)
    }
}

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

$temp = Join-Path ([IO.Path]::GetTempPath()) ('assdrip-arms-' + [guid]::NewGuid().ToString('N'))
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
        '--crate-name', 'new_domain', '--crate-type', 'rlib',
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

    $reference = (Resolve-Path -LiteralPath $ReferenceRoot).ProviderPath
    Write-SolverSources $reference "$temp/original" $false
    Write-SolverSources $rust "$temp/candidate" $true
    $bench = @(
        '--extern', "original_domain=$release/libad_domain.rlib",
        '--extern', "original_geometry=$release/libad_geometry.rlib",
        '--extern', "new_domain=$temp/libnew_domain.rlib",
        '--extern', "new_geometry=$temp/libnew_geometry.rlib",
        '--test', "$rust/differential/arms/main.rs", '-o', "$temp/arms.exe"
    )
    $previous = $env:AD_ARMS_TEST_DIR
    try {
        $env:AD_ARMS_TEST_DIR = $temp
        & rustc @argsCommon @bench
    } finally {
        $env:AD_ARMS_TEST_DIR = $previous
    }
    if ($LASTEXITCODE) { throw 'Failed to compile the arms comparison.' }
    & "$temp/arms.exe" --test-threads=1 --nocapture
    if ($LASTEXITCODE) { throw "Arms comparison failed with exit code $LASTEXITCODE" }
}
finally {
    # rustc can leave these object files behind if the linker rejects a stale DLL.
    Get-ChildItem -LiteralPath $temp -File -Filter '*.rcgu.o' | ForEach-Object {
        Remove-Item -LiteralPath $_.FullName
    }
    foreach ($name in 'arms.exe', 'arms.pdb', 'libnew_domain.rlib', 'libnew_geometry.rlib', 'ad_core.dll', 'ad_core.lib') {
        [IO.File]::Delete((Join-Path $temp $name))
    }
    foreach ($variant in 'original', 'candidate') {
        $dir = Join-Path $temp $variant
        if (-not (Test-Path -LiteralPath $dir -PathType Container)) { continue }
        foreach ($module in 'contour', 'sections', 'axes', 'recovery', 'skirt', 'helpers', 'ground', 'frames', 'dropped', 'fastening', 'hanging', 'ensemble', 'fingerless', 'cuff') {
            [IO.File]::Delete((Join-Path $dir "$module.rs"))
        }
        if (-not (Get-ChildItem -LiteralPath $dir -Force)) { [IO.Directory]::Delete($dir) }
    }
    if (Get-ChildItem -LiteralPath $temp -Force) {
        Write-Warning "Unexpected build artifacts kept in $temp"
    } else {
        [IO.Directory]::Delete($temp)
    }
}
