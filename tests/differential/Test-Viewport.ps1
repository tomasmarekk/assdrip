#Requires -Version 7.2
<#
.SYNOPSIS
Compare the original and current single-garment editor on a hardware DX12 adapter.
.DESCRIPTION
Use two trusted checkouts and a completed candidate Build-Desktop.ps1 release.
The original checkout supplies its viewport, pointer queries, brush lookup and shader. Both renderers run
against the same live Scene, egui callbacks and wgpu device, without a window.
The default inputs are public fixtures. -Garment adds a user-supplied import.
.EXAMPLE
./tests/differential/Test-Viewport.ps1 -ReferenceRoot ../reference
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)] [string]$ReferenceRoot,
    [string]$CandidateRoot = (Join-Path $PSScriptRoot '../..'),
    [string]$CandidateTarget,
    [string]$Garment
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
if (!$IsWindows -or [Runtime.InteropServices.RuntimeInformation]::ProcessArchitecture -ne 'X64') {
    throw 'The DX12 renderer requires x64 Windows.'
}
$root = (Resolve-Path -LiteralPath "$PSScriptRoot/../..").ProviderPath
$reference = (Resolve-Path -LiteralPath $ReferenceRoot).ProviderPath
$candidate = (Resolve-Path -LiteralPath $CandidateRoot).ProviderPath
if ($reference -eq $candidate) { throw 'Use separate checkouts.' }
if (!$CandidateTarget) { $CandidateTarget = Join-Path $candidate 'target' }
$target = (Resolve-Path -LiteralPath $CandidateTarget).ProviderPath
$triple = 'x86_64-pc-windows-msvc'
$release = Join-Path $target "$triple/release"
$libs = Get-Content -Raw -LiteralPath "$release/stream-libs.json" | ConvertFrom-Json -AsHashtable
$run = @("$candidate/tests/fixtures")
if ($Garment) { $run += (Resolve-Path -LiteralPath $Garment).ProviderPath }
$app = 'native/rust/apps/assdrip'
$manifest = Get-Content -Raw -LiteralPath "$candidate/$app/Cargo.toml"
$version = [regex]::Match($manifest, '(?m)^version\s*=\s*"([^"]+)"').Groups[1].Value
if (!$version) { throw 'Missing desktop version.' }
$parent = (Resolve-Path -LiteralPath ([IO.Path]::GetTempPath())).ProviderPath
$name = 'assdrip-viewport-' + [guid]::NewGuid().ToString('N')
$temp = Join-Path $parent $name
$old = @{}
foreach ($key in 'CARGO_PKG_NAME','CARGO_PKG_VERSION','CARGO_MANIFEST_DIR','ASSDRIP_HOME','OUT_DIR','TMP','TEMP') {
    $old[$key] = [Environment]::GetEnvironmentVariable($key)
}
$null = New-Item -ItemType Directory -Path $temp
try {
    & "$root/packaging/Copy-DesktopPair.ps1" -Release $release -Destination $temp -Pair Kernel
    Write-Output "ad_core.dll SHA256=$((Get-FileHash -LiteralPath "$temp/ad_core.dll").Hash)"
    # A separate source checkout has no target/link. That shared directory
    # can also belong to a newer build even when it exists.
    $artifacts = Get-Content -Raw -LiteralPath "$release/desktop-artifacts.json" | ConvertFrom-Json -AsHashtable
    $winlib = 'windows.0.52.0.lib'
    Copy-Item -LiteralPath "$release/$winlib" -Destination $temp
    if ((Get-FileHash -LiteralPath "$temp/$winlib").Hash -cne $artifacts[$winlib]) {
        throw 'Wrong Windows import library. Rebuild with Build-Desktop.ps1.'
    }
    $flags = @(
        '+1.97.0','--edition=2024','--target',$triple,'-C','opt-level=1',
        '-L',"dependency=$release/deps",'-L',"dependency=$target/release/deps",'-L',"native=$temp"
    )
    foreach ($crate in 'ad_domain','ad_interchange','ad_geometry','ad_project','ad_motion','ad_import') {
        $flags += @('--extern', "$crate=$release/lib$crate.rlib")
    }
    foreach ($crate in 'bytemuck','glam','serde','serde_json','eframe','tauri','getrandom','pollster','rfd','image','tempfile') {
        $file = $libs[$crate]
        if ($file -cnotmatch "^lib$crate-[0-9a-f]+\.rlib$") {
            throw "Missing or invalid $crate artifact. Rebuild with Build-Desktop.ps1."
        }
        $flags += @('--extern', "$crate=$release/deps/$file")
    }

    # The host's private Scene and drawing methods need their real module tree.
    # Compile a console entry instead of starting the desktop or bundling Tauri.
    $src = "$temp/$app/src"
    $null = [IO.Directory]::CreateDirectory("$temp/$app")
    $null = [IO.Directory]::CreateDirectory("$temp/packaging")
    Copy-Item -LiteralPath "$candidate/packaging/DefaultEngine.ini","$candidate/packaging/plugin-files.txt" -Destination "$temp/packaging"
    Copy-Item -LiteralPath "$candidate/$app/src" -Destination $src -Recurse
    $null = [IO.Directory]::CreateDirectory("$src/reference")
    # Keep both the row lookup and the sparse mark lookup independent of
    # the candidate's batch API. Only the scratch module uses these names.
    $renderer = [IO.File]::ReadAllText("$reference/apps/assdrip/src/viewport.rs")
    $brushes = [IO.File]::ReadAllText("$reference/apps/assdrip/src/brushes.rs")
    $overlay = [regex]::Matches($brushes, '(?ms)^    pub fn overlay\(.*?^    \}\r?$')
    $weight = [regex]::Matches($brushes, '(?ms)^fn weight_at\(.*?^\}\r?$')
    if ($overlay.Count -ne 1 -or $weight.Count -ne 1 -or
        [regex]::Matches($renderer, 'scene\.brushes\.overlay\(').Count -ne 1) {
        throw 'Reference brush API changed. Review the DX12 comparison.'
    }
    $renderer = $renderer.Replace('scene.brushes.overlay(', 'scene.brushes.reference_overlay(')
    [IO.File]::WriteAllText("$src/reference/mod.rs", $renderer.Replace('.mask.hidden(', '.mask.reference_hidden('))
    $lookup = $weight[0].Value.Replace('fn weight_at(', 'fn reference_weight_at(')
    $row = $overlay[0].Value.Replace('fn overlay(', 'fn reference_overlay(').Replace('weight_at(', 'reference_weight_at(')
    # The reference reads a BTreeMap. Rebuild that view only in the fixture.
    if (!$row.Contains('d.samples.get(&index)')) { throw 'Reference brush storage changed.' }
    $row = $row.Replace('d.samples.get(&index)', 'd.reference_marks().get(&index).copied()')
    [IO.File]::AppendAllText("$src/brushes.rs", "`n$lookup`nimpl Brushes {`n$row`n}`n")
    # Compile the original ray, closest-hit loop, depth/size conversion and
    # barycentric projection in the same runner. The candidate must never
    # serve as its own reference, even through the geometry compatibility API.
    function Get-ReferenceFragment([string]$Source, [string]$Pattern) {
        $parts = [regex]::Matches($Source, '(?ms)' + $Pattern)
        if ($parts.Count -ne 1) { throw "Reference pointer API changed. Review $Pattern" }
        $parts[0].Value
    }
    # Replay the same egui response twice. Use the original keyboard, mouse,
    # brush ownership and framing functions without any candidate camera code.
    $editor = [IO.File]::ReadAllText("$reference/apps/assdrip/src/main.rs")
    # Replay the complete motion controls against two independent egui contexts.
    $motion = '^    fn motion\(.*?^    \}\r?$'
    $controls = @(
        'impl Panel {'
        (Get-ReferenceFragment $editor $motion).Replace('fn motion(', 'fn original(')
        (Get-ReferenceFragment ([IO.File]::ReadAllText("$src/lib.rs")) $motion)
        '}'
    )
    [IO.File]::WriteAllLines("$src/motion_controls.rs", [string[]]$controls)
    Copy-Item -LiteralPath "$root/native/rust/differential/playback.rs" -Destination "$src/playback.rs"
    $scene = [IO.File]::ReadAllText("$reference/apps/assdrip/src/scene.rs")
    # The candidate now plans both surfaces in Blood. Give the reference
    # renderer its own original scene iterator, including anchor overrides.
    $objects = Get-ReferenceFragment $scene '^    pub fn objects\(.*?^    \}\r?$'
    [IO.File]::AppendAllText("$src/scene.rs", [Environment]::NewLine + 'impl Scene {' +
        $objects + '}' + [Environment]::NewLine)
    $handles = [IO.File]::ReadAllText("$reference/apps/assdrip/src/gizmo.rs")
    $navigation = Get-ReferenceFragment $editor '^        if !s\.gizmo\.active\(\) && !ui\.ctx\(\)\.egui_wants_keyboard_input\(\) \{.*?(?=^        let rs = frame\.wgpu_render_state\(\))'
    $geometry = [IO.File]::ReadAllText("$reference/crates/ad-geometry/src/lib.rs")
    $contact = [IO.File]::ReadAllText("$reference/crates/ad-geometry/src/brush.rs")
    $mask = [IO.File]::ReadAllText("$reference/apps/assdrip/src/mask.rs")
    $inspect = [IO.File]::ReadAllText("$reference/apps/assdrip/src/inspect.rs")
    $homeCamera = Get-ReferenceFragment $scene '^    pub fn camera\(&self\).*?^    \}\r?$'
    $focus = Get-ReferenceFragment $inspect '^    pub fn frame_selection\(.*?^    \}\r?$'
    $placing = Get-ReferenceFragment $handles '^pub fn visible\(s: &Scene\).*?^\}\r?$'
    $orbit = @(
        'use crate::{reference::Camera, gizmo::Mode};'
        'impl Scene {'
        $homeCamera.Replace('fn camera(', 'fn reference_camera(')
        $focus.Replace('fn frame_selection(', 'fn reference_focus(')
        '}'
        $placing
        'fn original(s: &Scene, playing: bool, ui: &Ui, response: &egui::Response, c: &mut Camera) -> (bool, bool) {'
        $navigation.Replace('self.playing','playing').Replace('s.camera()', 's.reference_camera()').Replace('s.frame_selection(', 's.reference_focus(').Replace('gizmo::visible(s)', 'visible(s)')
        '(placing, brushing)'
        '}'
    )
    [IO.File]::WriteAllLines("$src/reference_orbit.rs", [string[]]$orbit)
    Copy-Item -LiteralPath "$root/native/rust/differential/orbit.rs" -Destination "$src/orbit.rs"
    $hidden = Get-ReferenceFragment $mask '^    pub fn hidden\(&self, index: usize\).*?^    \}\r?$'
    $contains = Get-ReferenceFragment $inspect '^    pub fn contains\(.*?^    \}\r?$'
    $pick = Get-ReferenceFragment $contact '^#\[derive\(Clone, Copy, Debug\)\]\r?\npub struct Contact \{.*?^pub fn pick_where\(.*?^\}\r?$'
    $view = Get-ReferenceFragment $brushes '^pub\(super\) struct View \{.*?^impl View \{.*?^\}\r?$'
    $pointer = @(
        'mod brush { use super::{DVec3, Face, triangle};'
        $pick
        '} use brush::Contact;'
        (Get-ReferenceFragment $geometry '^pub fn triangle\(.*?^\}\r?$')
        (Get-ReferenceFragment $geometry '^pub fn project\(.*?^\}\r?$')
        'impl crate::inspect::View {'
        $contains.Replace('fn contains(', 'fn reference_contains(')
        '}'
        (Get-ReferenceFragment $brushes '^fn nearest_vertex\(.*?^\}\r?$')
        $view.Replace('.mask.hidden(', '.mask.reference_hidden(').Replace('.view.contains(', '.view.reference_contains(')
    )
    [IO.File]::WriteAllLines("$src/reference_pointer.rs", [string[]]$pointer)
    [IO.File]::AppendAllText("$src/mask.rs", [Environment]::NewLine + 'impl Panel {' +
        $hidden.Replace('fn hidden(', 'fn reference_hidden(') + '}' + [Environment]::NewLine)
    Copy-Item -LiteralPath "$root/native/rust/differential/pointer.rs" -Destination "$src/pointer.rs"
    Copy-Item -LiteralPath "$reference/apps/assdrip/src/surface.wgsl" -Destination "$src/reference"
    Copy-Item -LiteralPath "$root/native/rust/differential/viewport.rs" -Destination "$src/viewport_test.rs"
    $lib = [IO.File]::ReadAllText("$src/lib.rs")
    $studio = [IO.File]::ReadAllText("$src/studio/mod.rs")
    if (!$lib.Contains('mod desktop;') -or !$studio.Contains('tauri::generate_context!()')) {
        throw 'Desktop entry point changed. Review the isolated runner.'
    }
    $entry = @(
        '#![allow(dead_code, unused_imports)]'
        '#[macro_use] mod viewport_test;'
        $lib.Replace('mod desktop;', 'mod reference;')
        'fn main() { viewport_test::run(); }'
    )
    [IO.File]::WriteAllLines("$src/lib.rs", $entry)
    [IO.File]::WriteAllText("$src/studio/mod.rs", $studio.Replace('tauri::generate_context!()', 'unreachable!("no Tauri window in off-screen test")'))
    foreach ($module in 'anchors','brushes','diagnostics','mask','scan','transfer_review','viewport') {
        [IO.File]::AppendAllText("$src/$module.rs", [Environment]::NewLine + "viewport_fixture!($module);")
    }

    $env:CARGO_PKG_NAME = 'assdrip'
    $env:CARGO_PKG_VERSION = $version
    $env:CARGO_MANIFEST_DIR = "$temp/$app"
    $env:ASSDRIP_HOME = "$temp/home"
    $env:OUT_DIR = [IO.Directory]::CreateDirectory("$temp/tmp").FullName
    $env:TMP = $env:TEMP = $env:OUT_DIR
    Push-Location $temp
    try {
        & rustc @flags --crate-name ad_viewport_test "$src/lib.rs" -o "$temp/render.exe"
        if ($LASTEXITCODE) { throw 'GPU comparison build failed.' }
        & "$temp/render.exe" @run
        if ($LASTEXITCODE) { throw 'DX12 renderer comparison failed.' }
    } finally { Pop-Location }
} finally {
    foreach ($key in $old.Keys) { [Environment]::SetEnvironmentVariable($key, $old[$key]) }
    $scratch = Get-Item -LiteralPath $temp
    if ($scratch.Parent.FullName -ne [IO.Path]::TrimEndingDirectorySeparator($parent) -or
        $scratch.Name -cne $name -or $scratch.LinkType) {
        throw 'Unexpected scratch path. Refusing cleanup.'
    }
    [IO.Directory]::Delete($scratch.FullName, $true)
}
