#Requires -Version 7.2
<#
.SYNOPSIS
Compare inspection overlays, painted handles, pointer hits and drag transformations off screen.
.DESCRIPTION
Use a trusted Rust checkout built for Windows x64, including its egui dependencies.
The reference supplies both its camera and its original handle function. The new
domain adapter is built in a private folder against the same glam and egui.
.EXAMPLE
./tests/differential/Test-Gizmo.ps1 -ReferenceRoot ../reference -ReferenceTarget ./target/reference
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)] [string]$ReferenceRoot,
    [Parameter(Mandatory)] [string]$ReferenceTarget,
    [string]$CoreDir = (Join-Path $PSScriptRoot '../../target/link')
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$triple = 'x86_64-pc-windows-msvc'
$rust = (Resolve-Path -LiteralPath "$PSScriptRoot/../../native/rust").ProviderPath
$deps = (Resolve-Path -LiteralPath "$ReferenceTarget/$triple/release/deps").ProviderPath
$old = (Resolve-Path -LiteralPath "$ReferenceRoot/apps/assdrip/src").ProviderPath
$glam = @(Get-ChildItem -LiteralPath $deps -File -Filter 'libglam-*.rlib')
$egui = @(Get-ChildItem -LiteralPath $deps -File -Filter 'libegui-*.rlib')
if ($glam.Count -ne 1 -or $egui.Count -ne 1) { throw 'Expected one glam and egui in the reference target.' }
function Get-Section([string]$Source, [string]$Start, [string]$End) {
    $from = $Source.IndexOf($Start,[StringComparison]::Ordinal)
    if ($from -lt 0) { throw "Missing $Start" }
    $to = $Source.IndexOf($End,$from,[StringComparison]::Ordinal)
    if ($to -lt 0) { throw "Missing $End" }
    $Source.Substring($from,$to-$from)
}
$temp = Join-Path ([IO.Path]::GetTempPath()) ('assdrip-gizmo-' + [guid]::NewGuid().ToString('N'))
$previous = $env:AD_GIZMO_TEST_DIR
$null = New-Item -ItemType Directory -Path $temp
try {
    Copy-Item -LiteralPath "$CoreDir/ad_core.dll","$CoreDir/ad_core.lib" -Destination $temp
    Write-Output "ad_core.dll SHA256=$((Get-FileHash -LiteralPath "$temp/ad_core.dll").Hash)"
    $camera = [IO.File]::ReadAllText("$old/viewport.rs")
    [IO.File]::WriteAllText("$temp/camera.rs", (Get-Section $camera '#[derive(Clone)]' 'pub struct Renderer'))
    $view = [IO.File]::ReadAllText("$old/inspect.rs")
    $geometry = [IO.File]::ReadAllText("$old/../../../crates/ad-geometry/src/lib.rs")
    $projection = @(
        Get-Section $view 'impl View {' '    pub fn light_dir('
        '}'
        'mod ad_geometry { use super::*;'
        Get-Section $geometry 'pub fn triangle(' 'pub fn area_vector('
        '}'
    )
    [IO.File]::WriteAllLines("$temp/section.rs", $projection)
    foreach ($variant in 'original','candidate') {
        $src = if ($variant -eq 'original') { $old } else { "$rust/apps/assdrip/src" }
        $scan = [IO.File]::ReadAllText("$src/scan.rs")
        $review = [IO.File]::ReadAllText("$src/diagnostics.rs")
        # End the fixture at the next function in each source. The candidate
        # also validates topology for disk repairs outside the overlay.
        $afterOverlay = if ($variant -eq 'original') { 'fn save_repaired(' } else { 'fn checked_topology(' }
        $layers = @(
            'mod diagnostics { use super::*;'
            Get-Section $review 'pub fn outline' $afterOverlay
            '}'
            Get-Section $scan 'pub fn outline(' '/// Deterministic capture'
        )
        [IO.File]::WriteAllLines("$temp/${variant}_overlay.rs", $layers)
        $code = [IO.File]::ReadAllText("$src/gizmo.rs")
        $sections = @(
            if ($variant -eq 'original') {
                '#[derive(Clone, Copy)]'
                Get-Section $code 'struct Handle {' 'struct Drag {'
                Get-Section $code 'fn handle(' 'pub fn visible('
            } else {
                Get-Section $code 'fn paint(' 'pub fn visible('
            }
        )
        [IO.File]::WriteAllLines("$temp/$variant.rs", $sections)
        $edit = [IO.File]::ReadAllText("$src/../../../crates/ad-project/src/edit.rs")
        $drag = @(
            '#[derive(Clone, Copy)]'
            (Get-Section $edit 'pub struct Placement {' 'fn unit_factors(') -replace '(?m)^\s*#\[serde\(.*\)\]', ''
            Get-Section $edit 'impl Placement {' 'fn midpoint('
            if ($variant -eq 'original') {
                Get-Section $code 'fn rotation(' 'fn handle('
            } else {
                Get-Section $code 'fn target<' 'fn paint('
            }
        )
        [IO.File]::WriteAllLines("$temp/${variant}_drag.rs", $drag)
    }
    $env:AD_GIZMO_TEST_DIR = $temp
    $common = @(
        '+1.97.0', '--edition=2024', '--target', $triple, '-O',
        '-L', "dependency=$deps", '-L', "dependency=$ReferenceTarget/release/deps",
        '-L', "native=$temp", '--extern', "glam=$($glam[0].FullName)"
    )
    & rustc @common --crate-type rlib --crate-name ad_domain "$rust/crates/ad-domain/src/lib.rs" -o "$temp/libad_domain.rlib"
    if ($LASTEXITCODE) { throw 'Could not build the domain adapter.' }
    & rustc @common --extern "ad_domain=$temp/libad_domain.rlib" --extern "egui=$($egui[0].FullName)" "$rust/differential/gizmo.rs" -o "$temp/gizmo.exe"
    if ($LASTEXITCODE) { throw 'Could not compile the handle comparison.' }
    & "$temp/gizmo.exe"
    if ($LASTEXITCODE) { throw 'Handle comparison failed.' }
} finally {
    $env:AD_GIZMO_TEST_DIR = $previous
    foreach ($name in 'gizmo.exe','gizmo.pdb','ad_core.dll','ad_core.lib','libad_domain.rlib','camera.rs','original.rs','candidate.rs','original_drag.rs','candidate_drag.rs',
            'section.rs','original_overlay.rs','candidate_overlay.rs') {
        [IO.File]::Delete((Join-Path $temp $name))
    }
    Get-ChildItem -LiteralPath $temp -File -Filter '*.rcgu.o' | ForEach-Object { Remove-Item -LiteralPath $_.FullName }
    if (Get-ChildItem -LiteralPath $temp -Force) { Write-Warning "Unexpected build artifacts kept in $temp" }
    else { [IO.Directory]::Delete($temp) }
}
