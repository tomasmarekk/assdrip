#Requires -Version 7.2
<#
.SYNOPSIS
Compare the original Studio dress, sleeve and accessory fits on synthetic inputs.
.DESCRIPTION
Compiles private solver sections from trusted checkouts against their respective
geometry libraries. Build the candidate Blood core first. The harness requires
no GUI, model files or MetaHuman installation. It also checks the Windows
trigonometric rounding used in lattice columns and hanging sleeve rotations.
Runs both full outfit registration paths with their own topology and BVH.
Neckline refits use the solver's actual selection, collision and skin-merge
logic with controlled input drapes, fold-guard responses and skin samples.
Dress retries use both real scanners with controlled shoulder projections.
.EXAMPLE
cargo +1.97.0 build --manifest-path ../reference/Cargo.toml --release --locked --target x86_64-pc-windows-msvc -p ad-domain -p ad-geometry -p ad-motion --target-dir ./target/reference
./tests/differential/Test-Dress.ps1 -ReferenceRoot ../reference -ReferenceTarget ./target/reference
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][Alias('ReferenceSource')][string]$ReferenceRoot,
    [Parameter(Mandatory)][string]$ReferenceTarget,
    [string]$CoreDir = "$PSScriptRoot/../../target/link"
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

function Get-DressSection([string]$Code, [string]$First, [string]$After) {
    $from = $Code.IndexOf($First, [StringComparison]::Ordinal)
    if ($from -lt 0) { throw "Cannot find solver section starting with $First" }
    $to = $Code.IndexOf($After, $from + $First.Length, [StringComparison]::Ordinal)
    if ($to -lt 0) { throw "Cannot find end of $First before $After" }
    $Code.Substring($from, $to - $from)
}

function Write-DressSources([string]$Root, [string]$Variant, [string]$Destination) {
    $studio = Join-Path $Root 'apps/assdrip/src/studio'
    $dress = [IO.File]::ReadAllText("$studio/dress.rs").Replace("`r",'')
    $gown = [IO.File]::ReadAllText("$studio/dress/gown.rs").Replace("`r",'')
    $sleeves = [IO.File]::ReadAllText("$studio/dress/sleeves.rs").Replace("`r",'')
    $neck = [IO.File]::ReadAllText("$studio/dress/neckline.rs").Replace("`r",'')
    $trim = [IO.File]::ReadAllText("$studio/dress/neckline/trim.rs").Replace("`r",'')
    $arms = [IO.File]::ReadAllText("$studio/pattern/arms.rs").Replace("`r",'')
    $ground = [IO.File]::ReadAllText("$studio/pattern/arms/ground.rs").Replace("`r",'')
    $draped = [IO.File]::ReadAllText("$studio/pattern/arms/draped.rs").Replace("`r",'')
    $pattern = [IO.File]::ReadAllText("$studio/pattern.rs").Replace("`r",'')
    $skirt = [IO.File]::ReadAllText("$studio/pattern/skirt.rs").Replace("`r",'')
    $hem = [IO.File]::ReadAllText("$studio/pattern/hem.rs").Replace("`r",'')
    $hose = [IO.File]::ReadAllText("$studio/pattern/hosiery.rs").Replace("`r",'')
    $contour = [IO.File]::ReadAllText("$studio/contour.rs").Replace("`r",'')
    $mixed = [IO.File]::ReadAllText("$studio/pattern/arms/mixed.rs").Replace("`r",'')
    $original = $Variant -eq 'old'
    $register = Get-DressSection $arms 'pub(super) fn bounds(' '// The full-body preset'
    $fallback = if ($original) { Get-DressSection $register '    if fit_shoulder' '    let (length, depth)' }
                else { Get-DressSection $register '    if grade == Grade::Shoulders' '    let source = ShirtSource {' }
    $common = @(
        if ($original) {
            'use old_domain as ad_domain; use old_geometry as ad_geometry; use old_motion as ad_motion;'
        } else {
            'use new_domain as ad_domain; use new_geometry as ad_geometry;'
        }
        Get-DressSection $dress 'use ad_domain::' 'pub(super) mod gown;'
        'pub(super) mod gown { use super::*;'
        if ($original) {
            'pub(crate) fn hem_bits(points: &[DVec3]) -> u64 {'
            (Get-DressSection $gown '    let (a, b) = bounds(' '    let p = Pattern {').Replace('mesh.positions', 'points')
            'low.to_bits() }'
            'pub(crate) ' + (Get-DressSection $gown 'fn surrounds(' 'pub(in crate::studio) fn compare(')
            'pub(crate) ' + (Get-DressSection $gown 'fn vertical_channel(' 'pub(super) fn fit(')
        }
        Get-DressSection $gown '// Confirm bilateral' '#[cfg(test)]'
        '}'
        # Run the actual panel labelling and both arms up to the first
        # contour projection. The calf pass is compared independently.
        'pub(super) mod sleeves {'
        'mod contour { use super::*; use std::collections::HashMap;'
        if ($original) { (Get-DressSection $contour 'fn root(parent:' "`n}") + "`n}" }
        Get-DressSection $contour 'pub(super) fn seam_parents(' 'pub(crate) fn preserve_trim('
        '}'
        $fit = Get-DressSection $sleeves 'use super::*;' '    contour::strain::limit('
        # The candidate reads arm joints from the prepared envelope.
        # Only the later contour projection still needs the profile.
        if (!$original) { $fit = $fit.Replace('profile: &Profile,', '_profile: &Profile,') }
        $fit.Replace('gap: f64,', '_gap: f64,')
        'Ok(Some(source)) }'
        'fn move_hem(p:&mut [DVec3], origin:DVec3, height:f64, calf:f64) {'
        if ($original) { 'walking_room(p, origin, height, calf)' }
        else { 'registration::walking_room(p, Body {origin, height}, calf).unwrap()' }
        '} include!("sleeves_fixture.rs"); }'
        'mod neckline {'
        Get-DressSection $neck 'use super::*;' 'mod trim;'
        'mod trim {'
        Get-DressSection $trim 'use super::*;' '#[cfg(test)]'
        'pub(super) fn settings(g:&Guides, import:&Mesh, editing:bool) -> Vec<Vec<usize>> {'
        if ($original) {
            'let mut parts=Vec::new(); for part in &g.hardware {'
            'if !editing { parts.push(part.ids.clone()); continue; }'
            Get-DressSection $trim '        let rigid: Vec<_> = part' '        let transform = align(&rigid'
            'parts.push(rigid); } parts'
        } else {
            'let edited; let panels=if editing { edited=Guides::detect(import,true).unwrap().unwrap(); &edited.0 } else { &g.0 };'
            'panels.plan.ends[2..].windows(2).filter(|e|e[1]>e[0]).map(|e|panels.ids[e[0]..e[1]].to_vec()).collect()'
        }
        '} }'
        $neckStart = if ($original) { 'use trim::Hardware;' } else { 'pub(crate) use trim::move_hardware;' }
        (Get-DressSection $neck $neckStart '// Replace whole islands').Replace('#[cfg(test)]','')
        Get-DressSection $neck '// Replace whole islands' '#[cfg(test)]'
        if ($original) {
            'fn find_guides(mesh: &Mesh) -> Guides { Guides::find(mesh).unwrap() }'
            'fn bands(g:&Guides) -> [&[usize];4] { [&g.collar, &g.upper, &g.straps[0], &g.straps[1]] }'
        } else {
            'fn find_guides(mesh: &Mesh) -> Guides { Guides::find(mesh).unwrap().unwrap() }'
            'fn bands(g:&Guides) -> [&[usize];4] { let e=g.0.plan.ends; let ids=&g.0.ids;
                [&ids[..e[0]], &g.0.upper, &ids[e[0]..e[1]], &ids[e[1]..e[2]]] }'
        }
        'include!("neckline_fixture.rs");'
        '}'
        if ($original) {
            Get-DressSection $dress 'const RINGS: usize' 'pub(crate) fn skirt_weights('
            Get-DressSection $dress 'fn comparison_pose(' 'fn bind_with_envelope('
        } else {
            Get-DressSection $dress 'pub(crate) fn flared(' 'pub(crate) fn skirt_weights('
        }
        'fn resize_case(a: &Envelope, b: &Envelope, mesh: &Mesh) -> Result<Vec<DVec3>> {'
        if ($original) {
            Get-DressSection $dress '    let ratio = b.height / a.height;' '    let mut scan = Scanner::new(&to.body'
        } else {
            Get-DressSection $dress "    let next = a`n        .lattice" '    let mut scan = Scanner::new(&to.body'
        }
        'Ok(next) }'
        'fn retry_case(to:&Profile, mesh:&mut Mesh, b:&Projection, mut next:Vec<DVec3>, stop:&AtomicBool) -> Result<()> {'
        'use projection as contour;'
        $retry = Get-DressSection $dress '    let mut scan = Scanner::new(&to.body' '    ad_import::refresh_basis(source, mesh)?;'
        # This fixture starts just after the affine map with a controlled torso and centre.
        if ($original) { $retry }
        else { $retry.Replace('b.lattice.body', 'Body { origin:DVec3::new(b.centre.x,0.,b.centre.y), height:2. }') }
        'Ok(()) }'
        'pub(super) mod skirts { use super::*; use glam::DMat3;'
        Get-DressSection $pattern 'const STEPS:' '#[derive('
        $end = if ($original) { 'fn sides(' } else { 'type Shape =' }
        $start = if ($original) { 'fn smooth(' } else { 'struct Sections {' }
        Get-DressSection $pattern $start $end
        'mod contour { use super::*; use std::collections::HashMap;'
        if ($original) { (Get-DressSection $contour 'fn root(parent:' "`n}") + "`n}" }
        Get-DressSection $contour 'pub(super) fn seam_parents(' 'pub(crate) fn preserve_trim('
        '}'
        'mod arms { use super::*;'
        if ($original) { 'pub(super) fn default_length(p:Pattern)->bool { p.low==0.226 && p.high==0.57 }' }
        Get-DressSection $arms 'pub(super) fn bounds(' 'fn middle('
        if (-not $original) {
            'pub(super) fn pattern_error(f:ad_domain::kernel::pattern::Fault)->String {format!("{f:?}")}'
        }
        '}'
        'mod ad_motion { pub struct Transfer { pub skin:super::Skin, pub loss:Vec<(usize,f64)> }'
        if ($original) { 'pub use old_motion::{Weights,reduce};' }
        '}'
        'mod hem { use super::{ad_domain, ad_motion, ad_geometry};'
        Get-DressSection $hem 'use super::{' '#[cfg(test)]'
        '}'
        if (-not $original) {
            # The fixture runs the approved full-length hem on a skirt mesh.
            'impl Pattern {
                fn balance_hem(self, profile:&Profile, mesh:&Mesh, tx:&mut ad_motion::Transfer, limit:usize, stop:&AtomicBool)->Result<()> {
                    use ad_domain::kernel::pattern::orientation::PatternRoute;
                    let plan=PatternRoute { cut:2,low:0.052,high:0.879,cuff:0.58,maximum:limit as u64,..Default::default() }.plan(0,&[],&[]).unwrap();
                    assert_eq!(plan.balance,1);
                    hem::balance_hem(profile,mesh,tx,plan.maximum as usize,stop)
                }
            }'
        }
        if ($original) {
            Get-DressSection $skirt 'struct Section {' 'fn automatic('
            Get-DressSection $skirt 'fn divided(' 'pub(super) fn refine('
            'fn parts(src:&Sections,_:&AtomicBool)->Option<(f64,f64)> {
                divided(src).then(|| {
                    let ratio=src.origin.y/(src.origin.y+src.height);
                    ((0.868*ratio).min(0.396),0.868)
                })
            }'
            'fn turn(p:&mut [DVec3],up:DMat3,_:&AtomicBool){for v in p{*v=up * *v;}}'
            'fn axis(p:&[DVec3],_:&AtomicBool)->Option<DMat3>{
                let (lo,hi)=arms::bounds(p.iter().copied()).unwrap();
                upright(lo,hi,p)
            }'
            # Registration now includes the fallback when the channel is
            # inconclusive. Use the complete original decision for that case.
            'mod original_frame { use super::{DMat3,DVec3};'
            '#[derive(Clone,Copy,PartialEq)]'
            Get-DressSection $pattern 'pub(crate) enum Cut {' '#[derive('
            (Get-DressSection $pattern 'fn upright(cut:' 'fn ground_origin(').Replace('fn orient(', 'pub(super) fn orient(').Replace('skirt::upright(', 'super::upright(')
            '} pub(crate) fn registered(p:&[DVec3])->[u64;9]{
                let (lo,hi)=arms::bounds(p.iter().copied()).unwrap();
                original_frame::orient(original_frame::Cut::Skirt,lo,hi,p).to_cols_array().map(f64::to_bits)
            }'
        } else {
            'use ad_domain::kernel::{dress::Body, pattern::skirt as kernel};'
            (Get-DressSection $skirt 'pub(super) fn ranges(' '#[cfg(test)]').Replace('pub(super) fn ', 'fn ')
            'fn parts(src:&Sections,stop:&AtomicBool)->Option<(f64,f64)>{divided(src,stop).unwrap()}'
            'fn turn(p:&mut [DVec3],up:DMat3,stop:&AtomicBool){
                ad_domain::kernel::pattern::orientation::apply(p,Some(up),0,stop).unwrap()
            }'
            'fn axis(p:&[DVec3],stop:&AtomicBool)->Option<DMat3>{
                let [lo,hi]=ad_domain::kernel::pattern::retention::bounds(p,stop).unwrap();
                use ad_domain::kernel::pattern::orientation::{frame,Axis};
                frame(Axis::Skirt,0,[lo,hi],p,stop).unwrap().map(|(basis,_)|basis)
            }'
        }
        'fn fit(mesh:&Mesh,src:&Sections,body:&Sections,target:&Shape,p:Pattern,stop:&AtomicBool)->Option<Vec<DVec3>> {'
        if ($original) { 'register(mesh,src,body,target,p,stop)' }
        else { 'ranges(src,body,p.low,p.high).fit(&src.rows,&target.trunk,mesh.positions.clone(),stop).unwrap()' }
        '} include!("skirt_fixture.rs");'
        'pub(crate) mod hosiery { use super::*; use ad_geometry::Surface;'
        if ($original) {
            'use old_motion as ad_motion;'
            Get-DressSection $pattern 'fn place(a: Oval' '// Sleeves cut for'
        } else {
            'use ad_domain::kernel::pattern::hosiery as kernel;'
            'impl PairTables { fn sides(&self)->&[Oval]{ self.sides.as_flattened() } }'
        }
        Get-DressSection $hose 'pub(crate) struct Pair' 'impl Pattern {'
        # Isolate the classifier after choosing the up axis already tested above.
        'impl Pattern { fn detect(self,mesh:&Mesh,up:DMat3,stop:&AtomicBool)->Result<Option<Pair>> {'
        'let (lo,hi)=bounds(mesh.positions.iter().copied());'
        $scan = if ($original) { '        let size = (up *' } else { '        let stocking = kernel::detect(' }
        Get-DressSection $hose $scan '    pub(super) fn fit('
        'fn projected(&self,mesh:&Mesh,pattern:Pattern,gap:f64,stop:&AtomicBool)->Result<(Vec<DVec3>,f64)> {'
        if ($original) {
            Get-DressSection $hose '        let (lo, hi) = bounds(mesh.positions.iter().map(' '        let skirt = Pattern {'
            'assert_eq!(ids.len(), panel.positions.len()); let fitted_hem = at(hem);'
        } else {
            'let fitted_hem = self.span.hem;'
        }
        Get-DressSection $hose '        let (legs, ids) = self.part(mesh, true);' '        let body = Sections::new('
        'assert_eq!(ids.len(), legs.positions.len()); assert!(fitted_hem.is_finite());'
        'let body = Sections { origin:DVec3::new(0.01,-0.01,0.015),height:1.75,rows:Default::default() };'
        'let a=table_pair(0.13); let b=table_pair(0.085);'
        $map = if ($original) { '        let mut positions = Vec::with_capacity(ids.len());' } else { '        let range = skirt::ranges(' }
        (Get-DressSection $hose $map '        contour::conform(').Replace('skirt::', 'super::')
        'Ok((positions, fitted_hem)) }'
        $bind = Get-DressSection $hose '    pub(crate) fn bind(' '#[cfg(test)]'
        if ($original) { $bind.Replace('pub(crate) fn bind(', 'fn bind(') }
        else {
            $bind.Replace('pub(crate) fn bind(', 'fn bind_planned(')
            'impl Pair {
                fn bind(&self, profile:&Profile, mesh:&mut Mesh, stop:&AtomicBool)->Result<()> {
                    use ad_domain::kernel::pattern::orientation::PatternRoute;
                    let maximum=profile.meta["max_garment_influences"].as_u64().unwrap();
                    let plan=PatternRoute { cut:6,maximum,..Default::default() }.plan(0,&[],&[]).unwrap();
                    self.bind_planned(profile,mesh,plan.maximum as usize,stop)
                }
            }'
        }
        'include!("hosiery_fixture.rs"); } }'

        # Compile the actual orientation search, including whole-panel tests and
        # nearest-surface probes. Count each fit before any early return.
        'pub(super) mod outfits { use super::*; use glam::DMat3;'
        'include!("outfit_fixture.rs");'
        if (-not $original) {
            'use ad_domain::kernel::pattern::orientation;'
            Get-DressSection $pattern 'impl Pattern {' '/// Operate only on a private fit.'
        }
        Get-DressSection $mixed '    fn sample() -> Mesh {' '    #[test]'
        if ($original) { Get-DressSection $pattern 'fn smooth(' 'struct Sections {' }
        'mod contour { use super::*; use std::collections::HashMap;'
        if ($original) { (Get-DressSection $contour 'fn root(parent:' "`n}") + "`n}" }
        Get-DressSection $contour 'pub(super) fn seam_parents(' 'pub(crate) fn preserve_trim('
        '}'
        'mod arms { use super::*;'
        if (-not $original) {
            'mod ad_interchange { pub type Error = String; }'
            'use ad_domain::kernel::pattern::{self as kernel, ShirtSource, outfit};'
        }
        $register.Replace($fallback, '')
        'mod ground { use super::{ad_geometry, ad_domain};'
        (Get-DressSection $ground 'use super::{' '#[cfg(test)]').Replace('pub(in crate::studio::pattern)', 'pub(super)')
        '} mod mixed {'
        if ($original) { 'use super::ad_geometry;' }
        Get-DressSection $mixed 'use super::{' '#[cfg(test)]'
        '} mod draped {'
        Get-DressSection $draped 'use super::*;' '#[cfg(test)]'
        '}'
        'pub(super) fn drape_test(profile:&Profile, mesh:&Mesh, floor:f64, stop:&AtomicBool) -> Result<Option<Vec<DVec3>>> {'
        if ($original) { '    draped::fit(profile, mesh, &mesh.positions, (floor, 0., 1.75), stop)' }
        else { '    draped::fit(profile, mesh, &mesh.positions, &mesh.positions, (floor, 0., 1.75), stop)' }
        '}'
        $fit = Get-DressSection $arms '// The full-body preset' '#[cfg(test)]'
        $start = if ($original) { "    let (a, b) = bounds(mesh.positions.iter().copied())`n" }
                 else { '        let (mut frame, mut points) =' }
        if (-not $fit.Contains($start)) { throw "Missing $Variant outfit solver." }
        $fit.Replace($start, "    record(pattern);`n$start")
        '} }'
    )
    [IO.File]::WriteAllText("$Destination/${Variant}_dress.rs", ($common -join "`n"))

    # Focus on sleeve registration. The fixture supplies deterministic panel
    # labels and glove frames after the independent whole-outfit classifiers.
    $sources = @(
        'use super::*;'
        if (-not $original) {
            'use new_domain::kernel::pattern::{self as kernel, CostumeSource, ShirtSource};'
        }
        $register.Replace($fallback, '')
        'mod ground {'
        if (-not $original) { 'use new_domain as ad_domain;' }
        (Get-DressSection $ground 'use super::{' '// Only translate whole').Replace('pub(in crate::studio::pattern)', 'pub(super)')
        Get-DressSection $ground 'pub(super) fn gauntlets(' '#[cfg(test)]'
        '}'
        'pub(super) fn landmarks(p:&[DVec3], groups:&[Vec<usize>], profile:&Profile,narrow:bool)->Landmarks {'
        'let (lo,hi) = bounds(p.iter().copied()).unwrap();'
        if (-not $original) { 'let scan=ground::scan(p,groups).unwrap();' }
        'Landmarks {'
        if ($original) {
            'orientation:ground::orientation(lo,hi), short:ground::short_set(lo,hi,p),'
            'hands:ground::gauntlets(p,groups,profile),'
            'brim:ground::brim(p,groups), crown:ground::crown(p), boots:ground::paired_boots(p),'
            'ankles:ground::ankles(p,groups), panels:ground::lower_panels(p,groups,narrow),'
        } else {
            'orientation:ground::orientation(lo,hi).unwrap(), short:ground::short_set(lo,hi,p).unwrap(),'
            'hands:ground::gauntlets(p,groups,profile).unwrap(),'
            'brim:scan.brim!=0, crown:scan.crown!=0, boots:scan.paired!=0,'
            'ankles:(scan.ankles>0.).then_some(scan.ankles), panels:new_domain::kernel::pattern::ground::Islands::from_groups(groups).panels(p,narrow).unwrap(),'
        }
        '} }'
        ('include!("{0}_arm_fixture.rs");' -f $Variant)
    )
    [IO.File]::WriteAllText("$Destination/${Variant}_arms.rs", ($sources -join "`n"))
    $plan = if ($original) { '    // Shoulder width, drop from the top' } else { '    // Long cuffs can reach' }
    $apply = if ($original) { '    // Only the width of the upper part' } else { 'kernel::costume(' }
    $loose = if ($original) { '    let band = |sign: f64, d: f64| {' } else { '    let (Some(left)' }
    $helpers = [IO.File]::ReadAllText("$rust/differential/dress/arm_fixture.rs")
    if (-not $original) {
        # The reference takes a ready mask. Feed its underlying left, right
        # and skirt components to the new classifier instead.
        $helpers = $helpers.Replace('drape_sleeves!()', 'let labels = points.iter().zip(mask).map(|(p, arm)| {
            if arm { usize::from(p.x > 0.) } else { 2 }
        }).collect(); drape_sleeves!()')
    }
    $prepare = Get-DressSection $arms $plan '    let gauntlets = if paired {'
    if (-not $original) {
        $prepare = 'let panels = &new_domain::kernel::pattern::ground::Islands::from_groups(&topology.components);
            let source = CostumeSource {scale, high, ground:ground.y, height, cuff:pattern.cuff,
            head:head.into(), brim:brim.into(), narrow:narrow.into(), grounded:grounded.into(),
            off_center:off_center.into()};' + $prepare
    }
    $helpers = $helpers.Replace('prepare_sleeves!();', $prepare)
    $trim = if ($original) { '    if !fixed.is_empty() &&' } else { '    if protected &&' }
    $helpers = $helpers.Replace('map_sleeves!();', (Get-DressSection $arms $apply $trim))
    $helpers = $helpers.Replace('drape_sleeves!()', (Get-DressSection $draped $loose '#[cfg(test)]').TrimEnd().TrimEnd('}'))
    [IO.File]::WriteAllText("$Destination/${Variant}_arm_fixture.rs", $helpers)
}

$target = 'x86_64-pc-windows-msvc'
$rust = (Resolve-Path -LiteralPath "$PSScriptRoot/../../native/rust").ProviderPath
$reference = (Resolve-Path -LiteralPath $ReferenceRoot).ProviderPath
$release = (Resolve-Path -LiteralPath "$ReferenceTarget/$target/release").ProviderPath
$deps = Join-Path $release 'deps'
$glam = @(Get-ChildItem -LiteralPath $deps -File -Filter 'libglam-*.rlib')
if ($glam.Count -ne 1) { throw 'Expected one glam rlib in the isolated reference target.' }
$flags = @('+1.97.0', '--edition=2024', '--target', $target, '-O',
    '-L', "dependency=$deps", '--extern', "glam=$($glam[0].FullName)")
$libs = foreach ($name in 'domain','geometry','motion') {
    $path = (Resolve-Path -LiteralPath "$release/libad_$name.rlib").ProviderPath
    '--extern'
    "old_$name=$path"
}
$temp = Join-Path ([IO.Path]::GetTempPath()) ('assdrip-dress-' + [guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory -Path $temp
try {
    Copy-Item -LiteralPath "$CoreDir/ad_core.dll", "$CoreDir/ad_core.lib" -Destination $temp
    Write-Output "ad_core.dll SHA256=$((Get-FileHash -LiteralPath "$temp/ad_core.dll").Hash)"
    $flags += @('-L', "dependency=$temp", '-L', "native=$temp")
    foreach ($name in 'domain','geometry') {
        $inputs = @()
        if ($name -eq 'geometry') { $inputs += @('--extern', "ad_domain=$temp/libnew_domain.rlib") }
        & rustc @flags @inputs --crate-name "new_$name" --crate-type rlib `
            "$rust/crates/ad-$name/src/lib.rs" -o "$temp/libnew_$name.rlib"
        if ($LASTEXITCODE) { throw "Failed to build the candidate $name adapter." }
        $libs += @('--extern', "new_$name=$temp/libnew_$name.rlib")
    }
    Write-DressSources $reference 'old' $temp
    Write-DressSources $rust 'new' $temp
    foreach ($name in 'dress', 'pattern', 'gown', 'fixture', 'sleeves_fixture', 'neckline_fixture', 'skirt_fixture', 'hosiery_fixture', 'outfit_fixture') {
        Copy-Item -LiteralPath "$rust/differential/dress/$name.rs" -Destination $temp
    }
    & rustc @flags @libs "$temp/dress.rs" -o "$temp/dress.exe"
    if ($LASTEXITCODE) { throw 'Failed to compile the dress comparison.' }
    & "$temp/dress.exe"
    if ($LASTEXITCODE) { throw "Dress comparison failed with exit code $LASTEXITCODE" }
} finally {
    $outputs = @('dress.exe','dress.pdb','dress.rs','pattern.rs','gown.rs','fixture.rs','sleeves_fixture.rs','neckline_fixture.rs','skirt_fixture.rs','hosiery_fixture.rs','outfit_fixture.rs','libnew_domain.rlib',
        'libnew_geometry.rlib','ad_core.dll','ad_core.lib')
    foreach ($variant in 'old','new') {
        $outputs += @("${variant}_dress.rs","${variant}_arms.rs","${variant}_arm_fixture.rs")
    }
    foreach ($name in $outputs) { [IO.File]::Delete((Join-Path $temp $name)) }
    Get-ChildItem -LiteralPath $temp -File -Filter '*.rcgu.o' | ForEach-Object {
        Remove-Item -LiteralPath $_.FullName
    }
    if (Get-ChildItem -LiteralPath $temp -Force) {
        Write-Warning "Unexpected build artifacts kept in $temp"
    } else {
        [IO.Directory]::Delete($temp)
    }
}
