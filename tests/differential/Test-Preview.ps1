#Requires -Version 7.2
<#
.SYNOPSIS
Compare surface streams, bone palettes, placements and contact corrections byte for byte.
.DESCRIPTION
Build both trusted checkouts for Windows x64 with Rust 1.97.0. Use a distinct,
clean target per checkout. The candidate must have been built by Build-Desktop.ps1.
The runner copies each checkout's own stream.rs into isolated scratch space,
then links it against that checkout's release libraries. Fixtures come from
the candidate checkout and are shared verbatim between runs.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)] [string]$ReferenceRoot,
    [Parameter(Mandatory)] [string]$ReferenceTarget,
    [Parameter(Mandatory)] [string]$CandidateTarget,
    [string]$CandidateRoot = (Join-Path $PSScriptRoot '../..')
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path -LiteralPath "$PSScriptRoot/../..").ProviderPath
$reference = (Resolve-Path -LiteralPath $ReferenceRoot).ProviderPath
$candidate = (Resolve-Path -LiteralPath $CandidateRoot).ProviderPath
$targets = @(
    (Resolve-Path -LiteralPath $ReferenceTarget).ProviderPath
    (Resolve-Path -LiteralPath $CandidateTarget).ProviderPath
)
if ($reference -eq $candidate -or $targets[0] -eq $targets[1]) {
    throw 'Use separate checkouts and targets.'
}
$streams = @(
    "$reference/apps/assdrip/src/studio/stream.rs"
    "$candidate/native/rust/apps/assdrip/src/studio/stream.rs"
)
$triple = 'x86_64-pc-windows-msvc'
$temp = Join-Path ([IO.Path]::GetTempPath()) ('assdrip-preview-' + [guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory -Path $temp
try {
    $null = New-Item -ItemType Directory -Path "$temp/strain"
    Copy-Item -LiteralPath "$root/native/rust/differential/preview.rs" -Destination $temp
    Copy-Item -LiteralPath "$root/native/rust/differential/studio.rs" -Destination $temp
    Copy-Item -LiteralPath "$root/native/rust/differential/fabric.rs" -Destination $temp
    Copy-Item -LiteralPath "$root/native/rust/differential/grading_cases.rs" -Destination $temp
    for ($i = 0; $i -lt 2; $i++) {
        $release = Join-Path $targets[$i] "$triple/release"
        $deps = Join-Path $release 'deps'
        $name = @('reference','candidate')[$i]
        $flags = @(
            '+1.97.0', '--edition=2024', '-O', '--target', $triple,
            '-L', "dependency=$deps", '-L', "dependency=$($targets[$i])/release/deps"
        )
        foreach ($crate in 'ad_domain','ad_interchange','ad_geometry','ad_import','ad_project') {
            $flags += @('--extern', "$crate=$release/lib$crate.rlib")
        }
        $selection = if (Test-Path -LiteralPath "$release/stream-libs.json") {
            Get-Content -Raw -LiteralPath "$release/stream-libs.json" | ConvertFrom-Json -AsHashtable
        } else { @{} }
        foreach ($crate in 'glam','bytemuck') {
            $lib = @(Get-ChildItem -LiteralPath $deps -File -Filter "lib$crate-*.rlib")
            if ($selection.ContainsKey($crate)) {
                $lib = @($lib | Where-Object Name -eq $selection[$crate])
            }
            if ($lib.Count -ne 1) { throw "Expected one $crate rlib in the $name release." }
            $flags += @('--extern', "$crate=$($lib[0].FullName)")
        }
        $run = @("$candidate/tests/fixtures", "$temp/$name.bin")
        if ($i -eq 1) {
            & "$root/packaging/Copy-DesktopPair.ps1" -Release $release -Destination $temp -Pair Kernel
            Write-Output "ad_core.dll SHA256=$((Get-FileHash -LiteralPath "$temp/ad_core.dll").Hash)"
            $flags += @('-L',"native=$temp")
            $run += "$temp/reference.bin"
        }
        Copy-Item -LiteralPath $streams[$i] -Destination "$temp/stream.rs" -Force
        $studio = Split-Path -Parent $streams[$i]
        Copy-Item -LiteralPath "$studio/contour/panel.rs" -Destination "$temp/panel.rs" -Force
        $depth = if ($i -eq 0) {
            'Ok(Buried::measure(skin, a, stop)?.admits(&Buried::measure(skin, b, stop)?))'
        } else {
            # Isolate signed depth, including deliberately large changes of
            # position that are tested separately by the geometric guard.
            'let mut plan = PanelPlan::new(Support::Hand, 1);
             let index = skin.query_index();
             let mut gaps = Vec::new();
             let mut status = plan.review(a, a, &[], (&[], &[]), &[], stop).map_err(panel_failure)?;
             for (query, expected) in [(a, Review::Original), (b, Review::Candidate)] {
                 assert_eq!(status, expected);
                 sample_depth(&index, query, &mut gaps, stop)?;
                 status = plan.review(a, a, &[], (&[], &[]), &gaps, stop).map_err(panel_failure)?;
             }
             assert!(matches!(status, Review::Accept | Review::Decline));
             Ok(status == Review::Accept)'
        }
        Add-Content -LiteralPath "$temp/panel.rs" -Encoding utf8NoBOM -Value "
            pub(super) fn check_depth(skin:&Surface, a:&[DVec3], b:&[DVec3], stop:&AtomicBool) -> Result<bool> {
                $depth
            }"
        # Compare actual material grading, glove acceptance and the area
        # and floor checks separately, even if a fixture needs no correction.
        $panel = Get-Content -Raw -LiteralPath "$studio/contour/panel.rs"
        $gloves = Get-Content -Raw -LiteralPath "$studio/accessory/gloves.rs"
        $digits = [regex]::Match($gloves, '(?ms)^fn validate_digits\(.*?^}')
        if (!$digits.Success) { throw "Missing $name finger acceptance check." }
        $queries = @($digits.Value)
        if ($i -eq 0) {
            $plausible = [regex]::Match($gloves, '(?ms)^fn plausible_registration\(.*?^}')
            $median = [regex]::Match($panel, '(?ms)^    let scales = ratios\.map\(.*?^    \}\);')
            if (!$plausible.Success -or !$median.Success) { throw 'Missing reference material policy.' }
            $queries += $plausible.Value
            $grade = "let Some(ratios) = edge_ratios(mesh, points, sides, stop)? else {return Ok(None);};
                $($median.Value)
                Ok(Some(scales))"
            $samples = [regex]::Match($panel, '(?ms)^    let mut seen = HashSet::new\(\);.*?^    \}\r?$')
            if (!$samples.Success) { throw 'Missing reference panel support selection.' }
            $support = "let pitch = support.pitch();
                let radius = support.travel();
                let target = support.clearance();
                $($samples.Value)
                Ok(samples.into_iter().map(|id| id as u32).collect())"
            $accept = 'Ok(area(mesh, trial, after) <= area(mesh, base, before) && stable(mesh, base, trial, support, stop)?)'
        } else {
            $grade = 'scales(mesh, points, sides, false, stop)'
            $support = 'PanelPlan::new(support, 1).samples(&skin.query_index(), points, stop).map_err(panel_failure)'
            $accept = 'PanelPlan::new(support, after.len() + 1)
                .review(base, trial, &mesh.faces, (before,after), &[], stop).map(|r| r == Review::Original).map_err(panel_failure)'
        }
        Add-Content -LiteralPath "$temp/panel.rs" -Encoding utf8NoBOM -Value "
            pub(super) fn check_support(skin:&Surface, points:&[DVec3], support:Support, stop:&AtomicBool)
                -> Result<Vec<u32>> { $support }
            pub(super) fn check_scales(mesh:&Mesh, points:&[DVec3], sides:Option<&[bool]>, stop:&AtomicBool)
                -> Result<Option<[f64;2]>> { $grade }
            pub(super) fn check_cuts(mesh:&Mesh, trial:&[DVec3], before:&[ad_domain::FaceId], after:&[ad_domain::FaceId],
                support:Support, stop:&AtomicBool) -> Result<bool> {
                let base=&mesh.positions;
                $accept
            }"
        # Give the fixture access to the actual pressure acceptance check.
        $strain = Get-Content -Raw -LiteralPath "$studio/contour/strain.rs"
        $contact = Get-Content -Raw -LiteralPath "$studio/contour/strain/contact.rs"
        $strain.Replace('mod contact;', 'pub(super) mod contact;') |
            Set-Content -LiteralPath "$temp/strain/mod.rs" -Encoding utf8NoBOM
        $seam = if ($i -eq 1) { 'let seam = seam_parents(&mesh.positions, stop)?;' } else { '' }
        $parents = if ($i -eq 1) { '&seam, ' } else { '' }
        $relax = if ($i -eq 0) {
            'let links = Links::build(mesh, points, slack, stop)?;
             links.relax(points, passes, stop)?;'
        } else {
            'let links = links(mesh, points, slack, &seam, stop)?;
             strain::sweep(&seam,points,&links.edges,passes,None,stop).map_err(sweep_error)?;'
        }
        Add-Content -LiteralPath "$temp/strain/mod.rs" -Encoding utf8NoBOM -Value "
            pub(super) fn check_area(mesh: &Mesh, points: &mut [DVec3], stop: &AtomicBool) -> Result<()> {
                $seam
                keep_area(mesh, points, ${parents}stop)
            }
            pub(super) fn check_finish(skin:&Surface, mesh:&Mesh, points:&mut [DVec3], stop:&AtomicBool)->Result<()> {
                $seam
                finish(skin,mesh,points,${parents}stop)
            }
            pub(super) fn check_links(mesh: &Mesh, points: &mut [DVec3], slack: f64, passes: usize, stop: &AtomicBool) -> Result<usize> {
                $seam
                $relax
                Ok(links.edges.len())
            }"
        $contact = $contact.Replace('pub(super) fn relieve(', 'pub(in crate::studio) fn relieve(')
        $contact = $contact.Replace('fn share_pressure(', 'pub(in crate::studio) fn share_pressure(')
        if ($i -eq 1) {
            # Exercise the same pressure guard separately from search and re-projection.
            $contact += '
                fn safe(skin: &Surface, mesh: &Mesh, base: &[DVec3], trial: &[DVec3],
                    stop: &AtomicBool) -> Result<bool> {
                    ad_domain::kernel::relief::Check::Pressure.accepts(
                        &skin.query_index(), &mesh.faces, base, trial,
                        || ad_geometry::check(stop).map_err(author::failure), strain_error,
                    )
                }'
        }
        $contact.Replace('fn safe(', 'pub(in crate::studio) fn safe(') |
            Set-Content -LiteralPath "$temp/strain/contact.rs" -Encoding utf8NoBOM
        $source = Get-Content -Raw -LiteralPath "$studio/contour.rs"
        $queries += if ($i -eq 1) {
            'fn fixture_seam(points: &[DVec3]) -> Vec<usize> { seam_parents(points, &AtomicBool::new(false)).expect("valid seams") }'
        } else {
            'fn fixture_seam(points: &[DVec3]) -> Vec<usize> { seam_parents(points) }'
        }
        $shared = @('stencil','seam_parents')
        if ($i -eq 0) { $shared += 'sample_into' } else { $shared += 'sample_pages' }
        $queries += foreach ($function in $shared) {
            $part = [regex]::Match($source, "(?ms)^pub\(super\) fn $function\b.*?^}")
            if (!$part.Success) { throw "Cannot find $function in $name." }
            $part.Value
        }
        $batch = [regex]::Match($source, '(?ms)^pub\(super\) fn sample_batches\b.*?^}')
        if ($batch.Success) { $queries += $batch.Value }
        if ($i -eq 0) {
            $queries += @'
use std::collections::HashMap;
fn grid_case(points:&[DVec3], pitch:f64) -> (Vec<[(usize, f64); 8]>,Vec<[usize;2]>) {
    let mut nodes = HashMap::new();
    let rows = points.iter().map(|&p| stencil(p, pitch, &mut nodes)).collect();
    let mut links = vec![];
    for (&cell, &i) in &nodes {
        for axis in glam::I64Vec3::AXES {
            if let Some(&j) = nodes.get(&(cell + axis)) { links.push([i, j]); }
        }
    }
    links.sort_unstable();
    (rows,links)
}
'@
        } else {
            $queries += @'
fn grid_case(points:&[DVec3], pitch:f64) -> (Vec<[(usize, f64); 8]>,Vec<[usize;2]>) {
    let mut nodes = kernel::Nodes::new(points.len());
    let stop = AtomicBool::new(false);
    let rows = stencil(points,pitch,&mut nodes,&stop).unwrap();
    let links = nodes.links(&stop).unwrap();
    (rows.into_iter().map(|r| r.map(|w|(w.0,w.1))).collect(),links)
}
'@
        }
        # Compile each version's actual private placement helpers together.
        $helpers = @('struct Slide','impl Slide','fn slide_grid','fn guard_spans','fn clear_faces','pub\(crate\) fn refine_accessory',
            'pub\(crate\) fn protect_motion','fn knee_allowance',
            'fn regularize_sleeves','pub\(super\) fn ease_sleeves',
            'pub\(crate\) struct Target','pub\(crate\) fn conform','pub\(crate\) fn checked_trim','fn repair')
        $pattern = Get-Content -Raw -LiteralPath "$studio/pattern.rs"
        $cut = [regex]::Match($pattern, '(?ms)^pub\(crate\) enum Cut\b.*?^}')
        if (!$cut.Success) { throw "Cannot find Cut in $name." }
        $queries += "pub(crate) mod pattern { #[derive(Clone,Copy,PartialEq)] $($cut.Value) }"
        if ($i -eq 0) {
            $helpers += @('fn sample_poses','fn fit_patches','fn sleeve_strain','fn smooth','fn root','struct Sample','impl Sample','fn patch','fn outer','fn armhole_ease',
                'fn rear_fold','impl Default for Region','#\[derive\(Clone, Copy\)\]\r?\nstruct Region')
            $queries += 'use glam::DMat3;'
            $queries += 'use self::clear_faces as crossing_case;'
        } else {
            $helpers += @('enum Bounds','fn contour_error','fn field_error','fn pivot')
            $queries += 'use ad_domain::kernel::{contour::{self as kernel, Clearance, Sample}, shape, spans::Spans};'
            $queries += @'
fn crossing_case(mesh:&Mesh, points:&mut [DVec3], skin:&Surface, samples:&[Sample],
    field:&mut [DVec3], stop:&AtomicBool) -> Result<()> {
    let spans = Spans::new(samples, points.len(), skin.query_index(), field).ok_or_else(contour_error)?;
    clear_faces(mesh, points, skin, spans, stop, Bounds::Free)
}
'@
        }
        foreach ($helper in $helpers) {
            $part = [regex]::Match($source, "(?ms)^$helper\b.*?^}")
            if (!$part.Success) { throw "Cannot find $helper in $name." }
            $queries += $part.Value
        }
        # The candidate reuses conform's full pose instead of cloning it in repair.
        $full = if ($i -eq 1) { '_full,' } else { '' }
        $queries += "fn repair_case(body:&Mesh, mesh:&Mesh, _full:&[DVec3], points:&mut [DVec3],
            target:&Target, stop:&AtomicBool) -> ad_geometry::Result<bool> {
            repair(body, mesh, &mesh.positions, $full points, target, stop)
        }"
        $refine = Get-Content -Raw -LiteralPath "$studio/../refine.rs"
        $queries += 'pub(crate) mod refine { use super::*;'
        $functions = if ($i -eq 0) { @('fn error','pub\(crate\) fn bind_gradient') }
            else { @('fn error','pub\(crate\) fn kernel_error') }
        foreach ($function in $functions) {
            $part = [regex]::Match($refine, "(?ms)^$function\b.*?^}")
            if (!$part.Success) { throw "Cannot find $function in $name." }
            $queries += $part.Value
        }
        $queries += '}'
        $distance = Get-Content -Raw -LiteralPath "$studio/proximity.rs"
        $ipc = $distance.IndexOf('#[tauri::command]')
        if ($ipc -le 0) { throw "Cannot isolate distance texture in $name." }
        $queries += "mod proximity {`n" + $distance.Substring(0,$ipc) + "`n}"
        $arms = Get-Content -Raw -LiteralPath "$studio/bind_pose.rs"
        $queries += "mod bind_pose {`n" + $arms.Replace('#[derive(serde::Serialize)]','') + "`n}"
        $brushes = Get-Content -Raw -LiteralPath "$studio/../brushes.rs"
        $functions = if ($i -eq 0) { @('error','from_anchor','repin_above','sleeve_joints') }
            else { @('error','failed_stamp','stroke_error','fixture_stroke','from_anchor') }
        $anchors = foreach ($function in $functions) {
            $part = [regex]::Match($brushes, "(?ms)^fn $function\b.*?^}")
            if (!$part.Success) { throw "Cannot find $function in $name." }
            $part.Value
        }
        if ($i -eq 0) {
            $anchors += @'
use ad_geometry::brush::Patch;
fn anchor_surface(faces: &[Face], points: &[DVec3]) -> Patch {
    Patch::new(faces, points)
}
fn select(points: &[DVec3], patch: &Patch, face: [u32;3], height: f64, cord: bool,
          repin: Option<(&[u8], &BTreeSet<usize>)>) -> Result<Vec<(usize, f64)>> {
    let mut ids = from_anchor(points,patch,face,height,cord)?;
    if let Some((old,frozen)) = repin {
        repin_above(&mut ids,points,patch,height,old,frozen);
    }
    Ok(ids)
}
'@
            $preset = [regex]::Match($brushes, '(?ms)^pub\(crate\) fn fabric_preset\b.*?^}').Value
            $bounds = [regex]::Match($preset, '(?ms)^    let \(lo, hi\).*?(?=^    let frozen)').Value
            $mask = [regex]::Match($preset, '(?ms)^    let mask = points.*?(?=^    set_movement)').Value
            if (!$bounds -or !$mask) { throw 'Cannot isolate the reference fabric preset.' }
            $anchors += "fn preset(points: &[DVec3], skin: &Skin, rig: &ad_domain::Skeleton, frozen: &BTreeSet<usize>) -> Result<Vec<u8>> {`n$bounds`nlet arms = sleeve_joints(rig);`n$mask`nlet mask: Vec<u8> = mask;`nOk(if mask.iter().any(|&v| v > 0) { mask } else { Vec::new() })`n}"
        } else {
            $anchors += @'
use ad_domain::kernel::{brush::{fabric,stroke}, topology::KernelError};
use self::from_anchor as select;
fn anchor_surface<'a>(faces: &'a [Face], _: &[DVec3]) -> &'a [Face] { faces }
fn preset(points: &[DVec3], skin: &Skin, rig: &ad_domain::Skeleton, frozen: &BTreeSet<usize>) -> Result<Vec<u8>> {
    fabric::preset(points,skin,&rig.0,frozen).map_err(stroke_error)
}
'@
        }
        $anchors | Set-Content -LiteralPath "$temp/anchors.rs" -Encoding utf8NoBOM
        $queries += & "$PSScriptRoot/Get-GradeSource.ps1" -Studio $studio -FixtureStudio (Split-Path -Parent $streams[0]) -Candidate:($i -eq 1)
        $queries | Set-Content -LiteralPath "$temp/queries.rs" -Encoding utf8NoBOM
        & rustc @flags "$temp/preview.rs" -o "$temp/$name.exe"
        if ($LASTEXITCODE) { throw "Could not compile the $name preview stream." }
        & "$temp/$name.exe" @run
        if ($LASTEXITCODE) { throw "Preview comparison failed for $name." }
    }
    Write-Output "All preview bytes match. SHA256=$((Get-FileHash -LiteralPath "$temp/candidate.bin").Hash)"
} finally {
    foreach ($name in 'preview.rs','stream.rs','studio.rs','queries.rs','panel.rs','strain/mod.rs','strain/contact.rs',
        'fabric.rs','anchors.rs','grading_cases.rs',
        'reference.exe','reference.pdb','reference.bin',
        'candidate.exe','candidate.pdb','candidate.bin','ad_core.dll','ad_core.lib') {
        [IO.File]::Delete((Join-Path $temp $name))
    }
    if (Test-Path -LiteralPath "$temp/strain") { [IO.Directory]::Delete("$temp/strain") }
    [IO.Directory]::Delete($temp)
}
