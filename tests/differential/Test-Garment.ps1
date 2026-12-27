#Requires -Version 7.2
<#
.SYNOPSIS
Compare Studio layering, accessory placement, gloves, footwear, headwear, hoods, straps, internal caps and openings with a trusted Rust checkout.
.DESCRIPTION
Compiles the actual private solver functions from both checkouts in temporary
modules. The fixtures supply positions, rigs and settings directly, without
loading documents or creating windows. No source tree is changed. The tests
include the new domain and geometry adapters and the optimized Blood DLL.
.EXAMPLE
cargo +1.97.0 build --manifest-path ../reference/Cargo.toml --release --locked --target x86_64-pc-windows-msvc -p ad-domain -p ad-geometry --target-dir ./target/reference
./tests/differential/Test-Garment.ps1 -ReferenceRoot ../reference -ReferenceTarget ./target/reference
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
    $layers = Read-StudioSource $studio 'layering'
    $residual = Read-StudioSource $studio 'layering/residual'
    $tension = Read-StudioSource $studio 'layering/tension'
    $lining = Read-StudioSource $studio 'layering/lining'
    $accessory = Read-StudioSource $studio 'accessory'
    $footwear = Read-StudioSource $studio 'accessory/footwear'
    $shoeDetail = Read-StudioSource $studio 'accessory/footwear/detail'
    $shaft = Read-StudioSource $studio 'accessory/footwear/shaft'
    $sole = Read-StudioSource $studio 'accessory/footwear/sole'
    $headwear = Read-StudioSource $studio 'accessory/headwear'
    $visor = Read-StudioSource $studio 'accessory/headwear/visor'
    $crown = Read-StudioSource $studio 'accessory/headwear/crown'
    $hood = Read-StudioSource $studio 'accessory/hood'
    $band = Read-StudioSource $studio 'accessory/band'
    $harness = Read-StudioSource $studio 'accessory/harness'
    $pattern = Read-StudioSource $studio 'pattern'
    $caps = Read-StudioSource $studio 'accessory/caps'
    $cuff = Read-StudioSource $studio 'accessory/gloves/cuff'
    $gloves = Read-StudioSource $studio 'accessory/gloves'
    $coverage = Read-StudioSource $studio 'accessory/gloves/coverage'
    $releaseField = Read-StudioSource $studio 'accessory/gloves/release'
    $reserve = Read-StudioSource $studio 'accessory/gloves/reserve'
    $shell = Read-StudioSource $studio 'accessory/gloves/shell'
    $gauntlet = Read-StudioSource $studio 'accessory/gloves/gauntlet'
    $insert = Read-StudioSource $studio 'accessory/gloves/insertion'
    $landmarks = Read-StudioSource $studio 'accessory/gloves/landmarks'
    $spread = Read-StudioSource $studio 'accessory/gloves/spread'
    $openings = Read-StudioSource $studio 'openings'
    $frame = if ($Candidate) {
        Get-SolverSection $gloves 'use ad_domain::kernel::gloves::HandFrame;' 'pub(super) fn ease_palms('
        'fn fixture_hand(p:&Profile,left:bool)->Option<HandFrame>{hand_frame(p,left).unwrap()}'
    } else {
        'fn fixture_hand(p:&Profile,left:bool)->Option<HandFrame>{HandFrame::new(p,left)}'
    }
    $modules = @{
        contour = @(
            if (-not $Candidate) {
                'use std::collections::HashMap;'
                Get-SolverSection $contour 'pub(super) fn sample_into' '/// Slide a solved'
            } else {
                Get-SolverSection $contour 'pub(super) fn sample_batches' '/// Slide a solved'
            }
            if (-not $Candidate) { 'pub(super) ' + (Get-SolverFunction $contour 'stencil') }
            Get-SolverSection $contour 'pub(super) fn seam_parents' '// A virtual cut below'
        )
        layers = @(
            if ($Candidate) { 'use std::sync::atomic::Ordering;' }
            Get-SolverSection $layers 'use ad_domain::' 'use ad_project::edit::Layering'
            if ($Candidate) {
                $edit = Read-StudioSource $Root 'crates/ad-project/src/edit'
                (Get-SolverSection $edit 'impl Layering {' '    pub fn valid(self)') + '}'
            }
            Get-SolverSection $layers 'const REACH:' 'impl Layer {'
            Get-SolverSection $layers 'const CELL:' '// Only immutable layers'
            Get-SolverSection $layers '// Only immutable layers' 'fn solve(profile:'
            Get-SolverFunction $layers 'resolve'
            if ($Candidate) {
                @'
fn fit_collar(p: &Profile, s: &Surface, l: &[Layer], m: &mut [Arc<ad_domain::Mesh>], stop: &AtomicBool) -> Result<()> {
    let mut order = stack_order(p, l, &[], 0)?;
    // This fixture isolates the folded collar. The complete solve below
    // also includes tucks and the forward pressure pass.
    if let Some(neck) = order.neck {
        while let Some((pass, pairs)) = order.preparation().map_err(invalid)? {
            if pass.band != 0. {
                seat_collar(s, neck, l, m, pass, pairs, stop)?;
            }
        }
    }
    Ok(())
}
'@
            }
            if (-not $Candidate) { Get-SolverFunction $layers 'blade_share' }
        )
        residual = $residual.Substring($residual.IndexOf('use super::*;', [StringComparison]::Ordinal))
        tension = $tension.Substring($tension.IndexOf('use super::*;', [StringComparison]::Ordinal))
        lining = $lining.Substring($lining.IndexOf('use ad_domain::', [StringComparison]::Ordinal))
        helpers = @(
            Get-SolverFunction $accessory 'bounds'
            if (-not $Candidate) { Get-SolverFunction $accessory 'smooth' }
            if (-not $Candidate) { Get-SolverFunction $gloves 'center' }
        )
        pairs = @(
            $pieces = Read-StudioSource $studio 'accessory/pair'
            $hands = Read-StudioSource $studio 'accessory/gloves/pair'
            $islands = Read-StudioSource $studio 'accessory/gloves/islands'
            if ($Candidate) {
                'use ad_domain::kernel::accessory::placement::Plan;'
                (Get-SolverSection $accessory '// Availability and assignment' '#[cfg(test)]').Replace('fn assignment(', 'fn planned_assignment(')
                'fn assignment(draft: &ad_import::Draft, kind: Kind) -> Result<Option<Vec<bool>>> {'
                '    let plan = Plan {kind: kind as u8, ..Default::default()}.measure(&[],DVec3::ZERO,DVec3::ZERO).unwrap();'
                '    planned_assignment(draft, &plan)'
                '}'
                Get-SolverFunction $accessory 'supports_pair'
                Get-SolverFunction $accessory 'named_glove_sides'
            } else {
                Get-SolverSection $accessory '// Split only across' 'fn glove('
            }
            'mod pair {'
            Get-SolverSection $pieces 'use super::*;' '#[cfg(test)]'
            'pub(super) fn fixture(mesh: &Mesh, sides: &[bool], rest: &[DVec3]) -> Option<Mesh> {'
            if ($Candidate) {
                'separate_seams(mesh, sides, rest, &AtomicBool::new(false)).expect("valid pair")'
            } else {
                'separate_seams(mesh, sides, rest)'
            }
            '}'
            '} mod gloves {'
            if (-not $Candidate) {
                'mod islands {'
                Get-SolverSection $islands 'use super::*;' '#[cfg(test)]'
                '}'
            }
            (Get-SolverSection $hands 'use super::*;' '#[cfg(test)]').Replace(
                'pub(in crate::studio::accessory)', 'pub(super)').Replace(
                'super::super::pair::', 'super::pair::')
            '}'
            Get-SolverSection $islands '    fn sample(mesh:' '    #[test]'
        )
        footwear = @(
            $start = if ($Candidate) { 'use ad_domain::kernel::footwear' } else { 'pub(super) fn separation(' }
            $end = if ($Candidate) { 'mod tests {' } else { 'pub(super) use shaft::seat' }
            (Get-SolverSection $footwear $start $end).Replace('#[cfg(test)]', '')
            'mod detail { use super::ad_geometry;'
            (Get-SolverSection $shoeDetail 'use super::*;' '#[cfg(test)]').Replace('pub(in crate::studio::accessory)', 'pub(super)')
            '}'
        )
        shaft = @(
            if (-not $Candidate) { 'use super::ad_geometry;' }
            ($shaft.Substring($shaft.IndexOf('use super::*;', [StringComparison]::Ordinal))).Replace(
                'pub(in crate::studio::accessory)', 'pub(super)')
        )
        sole = @(
            (Get-SolverSection $sole 'use super::*;' 'pub(in crate::studio::accessory) fn settle').Replace(
                'pub(in crate::studio::accessory)', 'pub(super)').Replace('fn alternative(', 'pub(super) fn alternative(')
            if (-not $Candidate) {
                'pub(super) fn alternative(profile:&Profile, kind:Kind, sides:Option<&[bool]>, out:&[DVec3], stop:&AtomicBool) -> Result<Option<Vec<DVec3>>> {'
                Get-SolverSection $sole '    let mut alt = out.to_vec();' '    fit(out)?;'
                'Ok(adjusted.then_some(alt)) }'
                $sole.Substring($sole.IndexOf('#[cfg(test)]', [StringComparison]::Ordinal))
            }
            # Compare the two real contact passes around an identical synthetic refinement.
            'pub(super) fn contact(initial:Vec<DVec3>, out:&mut [DVec3]) -> Result<Vec<DVec3>> {'
            if ($Candidate) {
                'use super::super::footwear;'
                $start = '    if let Some(before) = before {'
            } else {
                'let sole = Some(bounds(initial.iter().copied()).0.y);'
                $start = '    if let (Some(floor), Some(before)) = (sole, before) {'
            }
            'let before = Some(initial);'
            $limits = Get-SolverSection $accessory $start '        footwear::restore(&profile.body'
            Get-SolverSection $limits $start '        contour::refine_accessory('
            'let first = out.to_vec(); for (i,p) in out.iter_mut().enumerate(){ if i%3==0 { p.y-=0.02; } else { p.x+=0.1; } }'
            $limits.Substring($limits.IndexOf('        contour::strain::resolve(', [StringComparison]::Ordinal)).Split([char]10) | Select-Object -Skip 1
            'Ok(first) } else { unreachable!() } }'
        )
        placement = @(
            '#[allow(dead_code)] #[derive(Clone, Copy, PartialEq, Debug)]'
            Get-SolverSection $accessory 'pub(super) enum Kind {' '#[derive('
            if (-not $Candidate) {
                (Get-SolverSection $accessory 'impl Kind {' '    fn other(') + '}'
            }
            Get-SolverFunction $accessory 'bone'
            if ($Candidate) {
                Get-SolverSection $accessory 'use ad_domain::kernel::accessory::placement' '#[cfg(test)]'
            } else {
                Get-SolverFunction $accessory 'seat_knot'
            }
            $pairStart = if ($Candidate) { '// Availability and assignment' } else { '// Split only across' }
            $alignStart = if ($Candidate) { 'fn align(' } else { 'fn yaw(' }
            Get-SolverSection $accessory $alignStart $pairStart
            if (-not $Candidate) {
                'mod pattern { use super::*; pub(super) ' + (Get-SolverFunction $pattern 'source_turns') + '}'
            }
            # The articulated fitter declined this cloud. Exercise the real
            # fallback on each side, including absolute and relative turns.
            Get-SolverFunction $accessory 'glove'
            'mod gloves { use super::*;'
            'pub(super) fn seat(_: &Profile, _: &[DVec3], _: DVec3, _: DMat3, _: f64, _: &AtomicBool) -> Result<Option<Vec<DVec3>>> { Ok(None) }'
            '}'
            # The candidate aligns the complete piece in Blood. Its separate
            # solver tests below still compare against the original modules.
            if (-not $Candidate) {
                'mod footwear { use super::*;'
                'mod sole {'
                (Get-SolverSection $sole 'use super::*;' 'fn arch(').Replace('pub(in crate::studio::accessory)', 'pub(crate)')
                '} pub(super) use sole::normalized;'
                Get-SolverSection $footwear 'fn score(' 'pub(super) fn orientation('
                'pub(super) ' + (Get-SolverFunction $footwear 'heading')
                'mod shaft {'
                (Get-SolverSection $shaft 'use super::*;' '#[cfg(test)]').Replace('pub(in crate::studio::accessory)', 'pub(crate)')
                '} pub(super) use shaft::seat; }'
                'mod hood {'
                Get-SolverSection $hood 'use super::*;' '// A detached collar'
                '}'
                'mod headwear { use super::*;'
                Get-SolverSection $headwear 'pub(super) fn orient(' 'pub(super) fn offsets('
                '} mod band {'
                Get-SolverSection $band 'use super::*;' '#[cfg(test)]'
                '}'
            }
        )
        headwear = @(
            '#[allow(dead_code)] #[derive(Clone, Copy, PartialEq)]'
            Get-SolverSection $accessory 'pub(super) enum Kind {' '#[derive('
            if (-not $Candidate) {
                Get-SolverFunction $accessory 'yaw'
                Get-SolverFunction $accessory 'forward'
            }
            $start = if ($Candidate) { 'use ad_domain::kernel::headwear' } else { 'pub(super) fn orient(' }
            $headwear.Substring($headwear.IndexOf($start, [StringComparison]::Ordinal))
            # Compare the external contour solver's exact input. Stop at
            # that boundary instead of declaring a synthetic fit successful.
            $fit = Get-SolverFunction $accessory 'adjust_headwear'
            $last = 'contour::strain::limit(mesh, &mut candidate, stop)?;'
            $external = (Get-SolverSection $fit 'contour::conform(' $last) + $last
            $fit.Replace($external, 'shell_boundary(profile, &candidate)?;').Replace(
                'headwear::offsets(', 'offsets(').Replace('headwear::rejected', 'rejected')
        )
        visor = $visor.Substring($visor.IndexOf('use super::*;', [StringComparison]::Ordinal))
        crown = $crown.Substring($crown.IndexOf('use super::*;', [StringComparison]::Ordinal))
        hood = @(
            Get-SolverSection $hood 'use super::*;' '// When the lining catches a jaw'
            Get-SolverSection $hood 'pub(super) fn clearance(' '#[cfg(test)]'
        )
        caps = (Get-SolverSection $caps 'use super::*;' '#[derive(Deserialize)]').Replace(
            'let rig = &profile.rig;', 'let rig = &profile.cap_rig();')
        band = Get-SolverSection $band 'use super::*;' '#[cfg(test)]'
        harness = @(
            if ($Candidate) {
                'use ad_domain::kernel::accessory::placement::{self, Plan};'
                Get-SolverFunction $accessory 'placement_error'
                (Get-SolverSection $harness 'use super::*;' '#[cfg(test)]').Replace(
                    '&profile.rig,', '&profile.cap_rig(),')
            } else {
                Get-SolverSection $harness 'use super::*;' '#[cfg(test)]'
            }
        )
        strap_helpers = Get-SolverFunction $accessory 'yaw'
        strap_turns = 'pub(super) ' + (Get-SolverFunction $pattern 'source_turns')
        cuff = (Get-SolverSection $cuff 'use super::*;' '#[cfg(test)]').Replace(
            'pub(in crate::studio::accessory)', 'pub(super)')
        accessory_weights = @(
            '#[derive(Clone, Copy, PartialEq)]'
            Get-SolverSection $accessory 'pub(super) enum Kind {' '#[derive('
            Get-SolverSection $accessory 'impl Kind {' '    fn other('
            '}'
            Get-SolverFunction $accessory 'bone'
            if ($Candidate) {
                'use super::{ad_domain, ad_geometry};'
                Get-SolverFunction $accessory 'skin'
                'fn assign(p:&Profile,v:&[DVec3],k:Kind,s:Option<&[bool]>)->Result<Skin> {'
                '    let result = skin(p,v,k,s,&AtomicBool::new(false));'
                '    if result.is_ok() {'
                '        let cancelled = skin(p,v,k,s,&AtomicBool::new(true));'
                '        if k == Kind::Gloves { assert_eq!(cancelled.unwrap(), *result.as_ref().unwrap()); } else { assert!(cancelled.is_err()); }'
                '    }'
                '    result'
                '}'
            } else {
                'use super::ad_domain::Influence;'
                Get-SolverSection $accessory 'struct Foot {' 'impl Accessory {'
                'fn assign(profile:&Profile,points:&[DVec3],kind:Kind,sides:Option<&[bool]>)->Result<Skin> {'
                '    if kind == Kind::Gloves {'
                $hands = Get-SolverSection $accessory 'let sides = sides.ok_or_else(|| invalid("Choose the hand for each glove.' '    } else if kind == Kind::Pair {'
                ($hands.Replace('        Skin {', '        return Ok(Skin {')).TrimEnd() + '); }'
                '    if kind != Kind::Pair { return skin(profile,points,kind); }'
                (Get-SolverSection $accessory 'let sides = sides.ok_or_else(|| invalid("Choose a foot for each shoe.' '    } else if matches!(kind, Kind::Tie | Kind::Belt | Kind::Hood)').Replace(
                    '&mesh.positions', 'points').TrimEnd().Replace("`n        output", "`n        Ok(output)")
                '}'
            }
            '#[test]'
            (Get-SolverSection $accessory '    fn toe_flex_preserves' '    #[test]')
        )
        glove_bind = @(
            if (-not $Candidate) { 'use ad_domain::BoneId;'; Get-SolverFunction $accessory 'bone' }
            if (-not $Candidate) { Get-SolverFunction $accessory 'yaw' }
            Get-SolverFunction $gloves 'seat'
            if (-not $Candidate) { Get-SolverFunction $gloves 'axes' }
            Get-SolverFunction $gloves 'bound_correction'
            if ($Candidate) {
                Get-SolverSection $gloves 'use ad_domain::kernel::gloves::field::{Pressure, ProbeError, Projection, Samples};' 'fn detect('
                'fn sampled_depth(surface:&ad_geometry::Surface, vertices:&[DVec3], ids:&[usize], stop:&AtomicBool)->Result<(usize,f64)> {'
                '    let value = Samples::Material(ids).measure(&surface.query_index(), vertices, None, stop).map_err(probe_failure)?;'
                '    Ok((value.inside, value.squared))'
                '}'
                'fn hand_pressure(surface:&ad_geometry::Surface, vertices:&[DVec3], mode:Projection, clear:bool, stop:&AtomicBool)->Result<Option<Pressure>> {'
                '    mode.solve(surface.query_index(), vertices, clear, stop).map_err(probe_failure)'
                '}'
            } else {
                Get-SolverSection $gloves 'fn depth(' 'fn detect('
                'use self::depth as sampled_depth;'
            }
            if ($Candidate) { Get-SolverFunction $gloves 'digit_error' }
            'mod reserve {'
            (Get-SolverSection $reserve 'use super::*;' '#[cfg(test)]').Replace(
                'fn restore(', 'pub(super) fn restore(')
            'pub(super) fn eased(p:&Profile, sides:&[bool], points:&[DVec3]) -> Option<Vec<DVec3>> {'
            if ($Candidate) {
                'room::relief(&palms(p).unwrap(), sides, points, None, &AtomicBool::new(false)).map_err(digit_error).unwrap()'
            } else {
                'let palms=[false, true].map(|s| Palm::new(p, s));'
                'points.iter().zip(sides).map(|(&v, &s)| palms[usize::from(s)].as_ref().map(|h| h.ease(v))).collect()'
            }
            '} }'
            'mod release {'
            (Get-SolverSection $releaseField 'use super::*;' '#[cfg(test)]').Replace(
                'fn limit(', 'pub(super) fn limit(')
            '}'
            $frame
            if ($Candidate) {
                Get-SolverSection $gloves '#[derive(Clone, Copy, PartialEq, Eq)]' 'struct Glove {'
                Get-SolverSection $gloves 'pub(super) fn ease_palms(' 'impl Glove {'
                'mod landmarks { use super::*; pub(super) fn proper(h:&HandFrame)->DMat3 {h.proper} }'
            } else {
                Get-SolverSection $gloves '#[derive(Clone, Copy, PartialEq, Eq)]' 'const DIGITS:'
                Get-SolverSection $gloves 'struct HandFrame {' 'impl Glove {'
                'mod landmarks { use super::*; pub(super) ' + (Get-SolverFunction $landmarks 'proper') + '}'
            }
            'mod coverage { use super::*;'
            if ($Candidate) {
                Get-SolverSection $coverage 'use ad_domain::kernel::gloves::' 'fn alignment('
            } else {
                'use std::collections::HashSet;'
                'mod landmarks { use super::*; pub(super) ' + (Get-SolverFunction $landmarks 'principal') + '}'
            }
            # Observe the real sample order and final placement independently
            # of whether the direction search approves a particular fixture.
            'pub(super) fn clouds(profile:&Profile, mesh:&Mesh, left:bool, current:&[DVec3],'
            '    turn:DMat3, shift:DVec3, stop:&AtomicBool) -> Result<Option<[Vec<DVec3>;4]>> {'
            (Get-SolverSection $coverage '    let Some(hand) =' '    // Preserve a successful').Replace(
                'landmarks::proper', 'super::landmarks::proper')
            if ($Candidate) {
                Get-SolverSection $coverage '        let seated = clouds.seat(' '        let surface ='
                'let (coarse, old, skin) = clouds.views();'
                'Ok(Some([coarse.to_vec(), old.to_vec(), skin.to_vec(), seated]))'
            } else {
                Get-SolverSection $coverage '        let mut seated = Vec::with_capacity' '        let surface ='
                'Ok(Some([coarse, old, skin, seated]))'
            }
            '}'
            'pub(super) ' + (Get-SolverFunction $coverage 'alignment')
            $coverage.Substring($coverage.IndexOf('#[cfg(test)]', [StringComparison]::Ordinal))
            '}'
        )
        shell = @(
            if (-not $Candidate) { 'use original_motion as ad_motion;' }
            $shell.Substring($shell.IndexOf('use super::*;', [StringComparison]::Ordinal)).Replace(
                'pub(in crate::studio::accessory)', 'pub(super)').Replace(
                'profile.meta["max_garment_influences"].as_u64().unwrap_or(8)', 'profile.limit')
        )
        gauntlet = @(
            # Both revisions stop at the two proposed surfaces. Test the
            # seam solver separately, before body-dependent contact checks.
            if ($Candidate) {
                Get-SolverSection $gauntlet 'use super::*;' 'pub(super) fn fit('
            } else {
                'struct Proposal { rigid:Vec<DVec3>, seated:Vec<DVec3> }'
                (Get-SolverSection $gauntlet 'use super::*;' '    bound_correction(').Replace(
                    'pub(super) fn fit(', 'fn propose(').Replace('Result<Option<Vec<DVec3>>>', 'Result<Option<Proposal>>')
                'Ok(Some(Proposal { rigid, seated })) }'
                $gauntlet.Substring($gauntlet.IndexOf('#[cfg(test)]', [StringComparison]::Ordinal))
            }
        )
        digits = @(
            if (-not $Candidate) { Get-SolverFunction $accessory 'bone' }
            if ($Candidate) {
                'const DIGITS: [&str; 5] = ["thumb","index","middle","ring","pinky"];'
                Get-SolverSection $gloves 'struct Glove {' '// For fused fingers'
                Get-SolverFunction $gloves 'digit_error'
                'use ad_domain::kernel::gloves::digits::Groups;'
                'fn groups(input:Vec<Vec<usize>>,n:usize)->Groups {'
                '    let mut order=Vec::new(); let ranges=std::array::from_fn(|i| {'
                '        let start=order.len(); order.extend(input[i].iter().map(|&v| v as u32)); [start,order.len()]'
                '    }); Groups {order,ranges,tags:vec![0;n]}'
                '}'
                'fn ordered(g:Groups)->Vec<Vec<usize>> {'
                '    g.ranges.iter().map(|&[a,b]|g.order[a..b].iter().map(|&v|v as usize).collect()).collect()'
                '}'
            } else {
                Get-SolverSection $gloves 'const DIGITS:' 'fn center('
                Get-SolverFunction $gloves 'axes'
                Get-SolverFunction $gloves 'separate'
                'fn groups(v:Vec<Vec<usize>>,_:usize)->Vec<Vec<usize>> {v}'
                'fn ordered(v:Vec<Vec<usize>>)->Vec<Vec<usize>> {v}'
            }
            Get-SolverFunction $gloves 'detect'
            # Use the actual graph construction, side order and chirality checks.
            $fit = Get-SolverSection $gloves 'pub(super) fn fit(' '    let mut points = mesh.positions.clone();'
            'fn identify(mesh:&Mesh, sides:&[bool], stop:&AtomicBool) -> Result<Option<Vec<Glove>>> {'
            $fit.Substring($fit.IndexOf('    let n = mesh.positions.len();', [StringComparison]::Ordinal))
            '    assert_eq!(n, sides.len()); Ok(Some(hands))'
            '}'
            $start = if ($Candidate) { 'type Binding =' } else { 'struct Chain {' }
            if ($Candidate) {
                Get-SolverSection $gloves $start 'pub(super) fn ease_palms('
            } else {
                Get-SolverSection $gloves $start '// Allow the ball of the palm'
                '}'
            }
            Get-SolverSection $gloves 'impl Glove {' '// Five disconnected tips'
            Get-SolverSection $gloves 'pub(super) fn surface_binding(' '#[cfg(test)]'
            if ($Candidate) {
                'fn row()->Binding { [Influence{bone:BoneId(0),weight:0.};3] }'
                'fn place(g:Glove,p:&Profile,v:&mut[DVec3],w:&mut[Binding])->bool {'
                '    g.place(p,v,w,&AtomicBool::new(false)).unwrap()'
                '}'
            } else {
                'use original_motion as ad_motion;'
                'fn row()->Binding { [(BoneId(0),0.);3] }'
                'fn place(g:Glove,p:&Profile,v:&mut[DVec3],w:&mut[Binding])->bool {'
                '    g.place(p,v,w).is_some()'
                '}'
            }
            '#[test]'
            (Get-SolverSection $gloves '    fn cuff_weights_are_sorted' "`n    }") + "`n    }"
        )
        insertion = @(
            if ($Candidate) {
                Get-SolverSection $insert 'use super::*;' 'fn track('
                Get-SolverSection $insert 'fn sample(' 'pub(super) fn finish('
            } else {
                # Supply the three joint positions directly to the reference
                # loop. Preserve its sampling order, gaps and digit radii.
                Get-SolverSection $insert 'use super::*;' 'impl Probe {'
                'fn sample(surface: &ad_geometry::Surface, [a,b,c]: [DVec3;3], thumb: bool) -> Result<Option<Vec<Probe>>> {'
                'let digit = if thumb { "thumb" } else { "index" };'
                'Ok(Probe::sample_raw(surface, a, b, c, digit)) }'
                'impl Probe {'
                'fn sample_raw(surface: &ad_geometry::Surface, a:DVec3, b:DVec3, c:DVec3, digit:&str) -> Option<Vec<Self>> {'
                Get-SolverSection $insert 'let d = c + (c - b)' 'fn contact('
                Get-SolverSection $insert 'fn contact(' 'pub(super) fn finish('
            }
            $insert.Substring($insert.IndexOf('mod tests {', [StringComparison]::Ordinal))
        )
        landmarks = @(
            'use super::*;'
            'use super::ad_domain;'
            'use ad_domain::{Bone, Mesh, Skeleton};'
            if (-not $Candidate) { 'use ad_domain::BoneId;' }
            'struct Profile { rig: Skeleton, body: Mesh }'
            if (-not $Candidate) { Get-SolverFunction $accessory 'bone' }
            Get-SolverFunction $gloves 'bound_correction'
            $frame
            if (-not $Candidate) {
                Get-SolverSection $gloves 'struct HandFrame {' '// Allow the ball of the palm'
                '}'
            }
            $start = if ($Candidate) { 'use ad_domain::kernel::gloves::{LandmarkError,' } else { 'use std::collections::HashMap;' }
            (Get-SolverSection $landmarks $start 'fn wrong_side(').Replace(
                'pub(super) fn proper(', 'fn proper(')
            Get-SolverFunction $landmarks 'thumb_points_back'
            $landmarks.Substring($landmarks.IndexOf('mod tests {', [StringComparison]::Ordinal))
        )
        spread = @(
            'use super::ad_domain;'
            if ($Candidate) { 'use ad_domain::{Bone, Mesh, Skeleton};' }
            else { 'use ad_domain::{Bone, BoneId, Mesh, Skeleton};' }
            'struct Profile { rig: Skeleton, body: Mesh }'
            'struct HandFrame { root: DVec3, length: f64 }'
            if (-not $Candidate) { Get-SolverFunction $accessory 'bone' }
            if (-not $Candidate) { Get-SolverFunction $gloves 'axes' }
            Get-SolverFunction $gloves 'bound_correction'
            (Get-SolverSection $spread 'use super::*;' 'pub(in crate::studio::accessory) fn place(').Replace('ad_interchange::Error', 'Error')
            Get-SolverFunction $spread 'place'
            if ($Candidate) {
                # Feed the synthetic wrist and orientation used by the original fixture.
                # All digit availability and target joints come from the production rig.
                'fn hand_frame(p:&Profile, left:bool) -> Result<Option<kernel::HandFrame>> {'
                '    let source = HandFrame::new(p, left).unwrap();'
                '    let mut hand = kernel::HandFrame::read(&p.rig, left, false).unwrap();'
                '    if let Some(h) = &mut hand {'
                '        h.root = source.root; h.length = source.length;'
                '        h.proper = landmarks::proper(&source);'
                '    } Ok(hand)'
                '}'
            }
            'fn fitted(p:&Profile, h:&HandFrame, frame:DMat3, left:bool, samples:&[DVec3], row:Row) -> Option<Map> {'
            if ($Candidate) {
                'use kernel::spread::Fit;'
                'let hand=hand_frame(p,left).unwrap()?; let joints=hand.spread()?; let stop=AtomicBool::new(false);'
                'let mut fit=Fit::new(h.root,h.length,frame); let [a,b,c,d]=row.fingers;'
                'let matched=fit.scan(samples,&[a,b,c,d,row.thumb],joints,&p.body.positions,&stop).unwrap();'
                'let mut auto=Fit::new(h.root,h.length,frame);'
                'assert_eq!(auto.register(samples,None,joints,&p.body.positions,&stop).unwrap(), matched);'
                'assert!(auto.support().eq(fit.support())); if !matched { return None; }'
                'Some(Map { pivot: fit.pivot, scale: fit.scale, turn: fit.turn, support: fit.support().collect() })'
            } else {
                'anchors(p, h, frame, left, samples, row)'
            }
            '}'

            'fn field_case(map:&Map,nodes:&std::collections::HashMap<glam::I64Vec3,usize>,stop:&AtomicBool) -> Result<Vec<DVec3>> {'
            if ($Candidate) {
                # This test supplies an explicit integer grid in reference ID
                # order. Production stencil construction is checked separately.
                'let mut points=vec![DVec3::ZERO;nodes.len()]; let mut links=vec![];'
                'for (&key,&i) in nodes { points[i]=key.as_dvec3()*STEP;'
                'for axis in glam::I64Vec3::AXES { if let Some(&j)=nodes.get(&(key+axis)) { links.push([i,j]); } } }'
                'links.sort_unstable(); map.field(&points,&links,stop)'
            } else {
                'map.field(nodes,stop)'
            }
            '}'
            $tests = $spread.IndexOf("mod tests {", [StringComparison]::Ordinal)
            if ($tests -lt 0) { throw 'Missing spread solver tests' }
            $spread.Substring($tests)
        )
        openings = @(
            Get-SolverSection $openings 'use ad_domain::' 'use ad_interchange::'
            Get-SolverSection $openings 'use glam::DVec3;' '#[derive(serde::Deserialize)]'
            if (-not $Candidate) {
                Get-SolverSection $openings '// Match the preview in split.ts.' '#[derive(serde::Deserialize)]'
            }
            Get-SolverSection $openings 'pub(super) enum Selection' 'pub(super) fn extract('
        )
    }
    $null = New-Item -ItemType Directory -Path $Destination
    foreach ($item in $modules.GetEnumerator()) {
        [IO.File]::WriteAllText((Join-Path $Destination "$($item.Key).rs"), ($item.Value -join "`n"))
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

$temp = Join-Path ([IO.Path]::GetTempPath()) ('assdrip-garment-' + [guid]::NewGuid().ToString('N'))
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
        # Include the private fixture for injecting the reference finger row.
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

    $reference = (Resolve-Path -LiteralPath $ReferenceRoot).ProviderPath
    $motion = @(
        '--crate-name', 'original_motion', '--crate-type', 'rlib',
        '--extern', "ad_domain=$release/libad_domain.rlib",
        '--extern', "ad_geometry=$release/libad_geometry.rlib",
        "$reference/crates/ad-motion/src/lib.rs", '-o', "$temp/liboriginal_motion.rlib"
    )
    & rustc @argsCommon @motion
    if ($LASTEXITCODE) { throw 'Failed to build the reference motion library.' }
    Write-SolverSources $reference "$temp/original" $false
    Write-SolverSources $rust "$temp/candidate" $true
    $bench = @(
        '--extern', "original_motion=$temp/liboriginal_motion.rlib",
        '--extern', "original_domain=$release/libad_domain.rlib",
        '--extern', "original_geometry=$release/libad_geometry.rlib",
        '--extern', "new_domain=$temp/libnew_domain.rlib",
        '--extern', "new_geometry=$temp/libnew_geometry.rlib",
        '--test', "$rust/differential/garment/main.rs", '-o', "$temp/garment.exe"
    )
    $previous = $env:AD_GARMENT_TEST_DIR
    try {
        $env:AD_GARMENT_TEST_DIR = $temp
        & rustc @argsCommon @bench
    } finally {
        $env:AD_GARMENT_TEST_DIR = $previous
    }
    if ($LASTEXITCODE) { throw 'Failed to compile the garment comparison.' }
    & "$temp/garment.exe" --test-threads=1 --nocapture
    if ($LASTEXITCODE) { throw "Garment comparison failed with exit code $LASTEXITCODE" }
}
finally {
    # rustc can leave these object files behind if the linker rejects a stale DLL.
    Get-ChildItem -LiteralPath $temp -File -Filter '*.rcgu.o' | ForEach-Object {
        Remove-Item -LiteralPath $_.FullName
    }
    foreach ($name in 'garment.exe', 'garment.pdb', 'liboriginal_motion.rlib', 'libnew_domain.rlib', 'libnew_geometry.rlib', 'ad_core.dll', 'ad_core.lib') {
        [IO.File]::Delete((Join-Path $temp $name))
    }
    foreach ($variant in 'original', 'candidate') {
        $dir = Join-Path $temp $variant
        if (-not (Test-Path -LiteralPath $dir -PathType Container)) { continue }
        foreach ($module in 'contour', 'layers', 'residual', 'tension', 'lining', 'helpers', 'placement', 'accessory_weights', 'glove_bind', 'shell', 'gauntlet', 'digits', 'insertion', 'landmarks', 'spread', 'openings', 'headwear', 'visor', 'crown', 'pairs', 'footwear', 'sole', 'shaft', 'hood', 'caps', 'cuff', 'band', 'harness', 'strap_helpers', 'strap_turns') {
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
