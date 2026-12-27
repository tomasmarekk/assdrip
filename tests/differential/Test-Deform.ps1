#Requires -Version 7.2
# Run after the reference Cargo release and the candidate Build-Desktop.ps1.
# Both targets must be trusted, separate x64 MSVC builds using Rust 1.97.0.
[CmdletBinding()]
param(
    [Parameter(Mandatory)] [string]$ReferenceTarget,
    [Parameter(Mandatory)] [string]$CandidateTarget
)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path -LiteralPath "$PSScriptRoot/../..").Path
$triple = 'x86_64-pc-windows-msvc'
$reference = (Resolve-Path -LiteralPath "$ReferenceTarget/$triple/release").Path
$candidate = (Resolve-Path -LiteralPath "$CandidateTarget/$triple/release").Path
if ($candidate -eq $reference) { throw 'Use separate reference and candidate targets.' }
$deps = Join-Path $reference 'deps'
$glam = @(Get-ChildItem -LiteralPath $deps -Filter 'libglam-*.rlib' -File)
if ($glam.Count -ne 1) { throw 'Expected one glam rlib in the isolated reference target.' }
$scratch = Join-Path $candidate ('deform-' + [guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory -Path $scratch
try {
    & "$root/packaging/Copy-DesktopPair.ps1" -Release $candidate -Destination $scratch -Pair Kernel
    Write-Output "ad_core.dll SHA256=$((Get-FileHash -LiteralPath "$scratch/ad_core.dll").Hash)"
    $flags = @('--edition=2024', '-O', '--target', $triple, '-L', "dependency=$deps",
        '-L', "native=$scratch", '--extern', "glam=$($glam[0].FullName)")
    # Use the production adapter under a distinct crate name to avoid symbol
    # collisions with the reference and keep this test outside both workspaces.
    & rustc +1.97.0 @flags --crate-type rlib --crate-name new_domain `
        "$root/native/rust/crates/ad-domain/src/lib.rs" -o "$scratch/libnew_domain.rlib"
    if ($LASTEXITCODE) { throw 'Failed to compile the candidate adapter.' }
    & rustc +1.97.0 @flags --extern "ad_domain=$reference/libad_domain.rlib" `
        --extern "new_domain=$scratch/libnew_domain.rlib" "$root/native/rust/differential/deform.rs" -o "$scratch/deform.exe"
    if ($LASTEXITCODE) { throw 'Failed to build the differential test.' }
    & "$scratch/deform.exe"
    if ($LASTEXITCODE) { throw 'The deformation comparison failed.' }
} finally {
    foreach ($name in 'deform.exe','deform.pdb','libnew_domain.rlib','ad_core.dll','ad_core.lib') {
        [IO.File]::Delete((Join-Path $scratch $name))
    }
    [IO.Directory]::Delete($scratch)
}
