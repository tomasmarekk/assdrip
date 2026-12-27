#Requires -Version 7.2
<#
.SYNOPSIS
Compare both Studio FBX writers byte for byte with synthetic geometry and rig stress cases.
.DESCRIPTION
Compiles the private FBX paths of two trusted Windows x64 checkouts. Build the
candidate Blood core first. The original release supplies shared input types,
image and JSON libraries. Both sides write real FBX and PNG files in temporary
folders. The test also cancels each scene before publishing output.
.EXAMPLE
cargo +1.97.0 build --manifest-path ../reference/Cargo.toml --release --locked --target x86_64-pc-windows-msvc -p ad-domain -p ad-project -p ad-import -p ad-interchange --target-dir ./target/reference
./tests/differential/Test-Fbx.ps1 -ReferenceRoot ../reference -ReferenceTarget ./target/reference
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][Alias('ReferenceSource')][string]$ReferenceRoot,
    [Parameter(Mandatory)][string]$ReferenceTarget,
    [string]$CoreDir = "$PSScriptRoot/../../target/link"
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

function Get-FbxSection([string]$Code, [string]$First, [string]$After) {
    $from = $Code.IndexOf($First, [StringComparison]::Ordinal)
    if ($from -lt 0) { throw "Missing FBX section $First" }
    $to = $Code.IndexOf($After, $from + $First.Length, [StringComparison]::Ordinal)
    if ($to -lt 0) { throw "Missing end of $First before $After" }
    $Code.Substring($from, $to - $from)
}

function Write-FbxSource([string]$Root, [string]$Variant, [string]$Destination) {
    $src = Join-Path $Root 'apps/assdrip/src'
    $fbx = [IO.File]::ReadAllText("$src/studio/fbx/mod.rs")
    $publish = [IO.File]::ReadAllText("$src/studio/publish.rs")
    $export = [IO.File]::ReadAllText("$src/export.rs")
    $parts = @(
        if ($Variant -eq 'original') {
            Copy-Item -LiteralPath "$src/studio/fbx/binary.rs" -Destination $Destination
            'mod binary;'
        }
        Get-FbxSection $fbx 'use ad_domain::' 'pub(super) fn write('
        if ($Variant -eq 'original') { 'mod publish {' } else { 'mod publish { use super::*;' }
        Get-FbxSection $publish 'pub(super) fn slug(' 'fn relative_package('
        '} mod export {'
        Get-FbxSection $export "pub(super) fn styled<" 'fn materials('
        '}'
        # Supply one prepared garment in an isolated stage and run the actual
        # per-piece writer, including PNG encoding and material references.
        'pub(super) fn write(m:&Mesh, profile:&Profile, draft:&Draft, layout:&ad_project::edit::Layout,'
        '    stage:&tempfile::TempDir, stop:&AtomicBool) -> Result<Vec<Value>> {'
        '    let name = String::from("SK_fixture");'
        (Get-FbxSection $fbx 'let file = format!("{name}.fbx");' 'files.push(').Replace('&piece.edit().history.current', 'layout')
        '    Ok(materials) }'
    )
    [IO.File]::WriteAllLines("$Destination/$Variant.rs", $parts)
}

$target = 'x86_64-pc-windows-msvc'
$rust = (Resolve-Path -LiteralPath "$PSScriptRoot/../../native/rust").Path
$reference = (Resolve-Path -LiteralPath $ReferenceRoot).Path
$release = (Resolve-Path -LiteralPath "$ReferenceTarget/$target/release").Path
$temp = Join-Path ([IO.Path]::GetTempPath()) ('assdrip-fbx-' + [guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory -Path $temp
try {
    Copy-Item -LiteralPath "$CoreDir/ad_core.dll", "$CoreDir/ad_core.lib" -Destination $temp
    Write-Output "ad_core.dll SHA256=$((Get-FileHash -LiteralPath "$temp/ad_core.dll").Hash)"
    $flags = @(
        '+1.97.0', '--edition=2024', '--target', $target, '-O',
        '-L', "dependency=$release/deps", '-L', "dependency=$ReferenceTarget/release/deps",
        '-L', "native=$temp"
    )
    $libs = foreach ($crate in 'glam','serde_json','image','tempfile') {
        $lib = @(Get-ChildItem -LiteralPath "$release/deps" -File -Filter "lib$crate-*.rlib")
        if ($lib.Count -ne 1) { throw "Expected one $crate rlib in the isolated reference target." }
        '--extern'
        "$crate=$($lib[0].FullName)"
    }
    & rustc @flags @libs --crate-type rlib --crate-name new_domain "$rust/crates/ad-domain/src/lib.rs" -o "$temp/libnew_domain.rlib"
    if ($LASTEXITCODE) { throw 'Failed to build the candidate FBX adapter.' }
    Write-FbxSource $reference original $temp
    Write-FbxSource $rust candidate $temp
    Copy-Item -LiteralPath "$rust/differential/fbx.rs" -Destination $temp
    $libs += @(
        '--extern', "old_domain=$release/libad_domain.rlib", '--extern', "new_domain=$temp/libnew_domain.rlib",
        '--extern', "ad_interchange=$release/libad_interchange.rlib",
        '--extern', "ad_project=$release/libad_project.rlib", '--extern', "ad_import=$release/libad_import.rlib"
    )
    & rustc @flags @libs "$temp/fbx.rs" -o "$temp/fbx.exe"
    if ($LASTEXITCODE) { throw 'Failed to build the FBX comparison.' }
    & "$temp/fbx.exe"
    if ($LASTEXITCODE) { throw "FBX comparison failed with exit code $LASTEXITCODE" }
} finally {
    foreach ($name in 'fbx.exe','fbx.pdb','fbx.rs','original.rs','candidate.rs','binary.rs','libnew_domain.rlib','ad_core.dll','ad_core.lib') {
        [IO.File]::Delete((Join-Path $temp $name))
    }
    Get-ChildItem -LiteralPath $temp -File -Filter '*.rcgu.o' | ForEach-Object {
        Remove-Item -LiteralPath $_.FullName
    }
    if (Get-ChildItem -LiteralPath $temp -Force) {
        Write-Warning "Unexpected compiler output retained in $temp."
    } else {
        [IO.Directory]::Delete($temp)
    }
}
