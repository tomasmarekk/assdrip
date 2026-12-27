#Requires -Version 7.2
<#
.SYNOPSIS
Compare saved outfit checks and layer edits with a trusted Rust checkout.
.DESCRIPTION
Compiles the private methods and the post-deserialization part of Wardrobe::open
from both trees, with the candidate domain adapter and optimized Blood DLL.
The inputs are in-memory outfits. No wardrobe files or windows are opened.
.EXAMPLE
cargo +1.97.0 build --manifest-path ../reference/Cargo.toml --release --locked --target x86_64-pc-windows-msvc -p ad-domain --target-dir ./target/reference
./tests/differential/Test-Outfits.ps1 -ReferenceRoot ../reference -ReferenceTarget ./target/reference
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)] [ValidateNotNullOrEmpty()] [string]$ReferenceRoot,
    [Parameter(Mandatory)] [ValidateNotNullOrEmpty()] [string]$ReferenceTarget,
    [ValidateNotNullOrEmpty()] [string]$CoreDir = (Join-Path $PSScriptRoot '../../target/link')
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

function Get-OutfitSection([string]$File, [string]$Pattern) {
    $source = [IO.File]::ReadAllText($File).Replace([string][char]13, '')
    $section = [regex]::Matches($source, $Pattern, [Text.RegularExpressions.RegexOptions]::Singleline)
    if ($section.Count -ne 1) { throw "Cannot identify a unique outfit section in $File." }
    $section[0].Groups[1].Value
}

function Write-OutfitMethods([string]$Root, [string]$Destination) {
    $studio = Join-Path (Resolve-Path -LiteralPath $Root).ProviderPath 'apps/assdrip/src/studio'
    $methods = @(
        if (!$Destination.EndsWith('original.rs')) {
            Get-OutfitSection "$studio/mod.rs" '(fn validate_names<.+?\n\})'
        }
        Get-OutfitSection "$studio/mod.rs" '(fn validate_name\(.+?\n\})'
        'pub(super) fn library(request: &Titles) -> Result<[String; 2]> {'
        Get-OutfitSection "$studio/closet.rs" '(let (?:name = validate_name\(&request.name\)\?;\s+let category = validate_name\(&request.category\)|\[name, category\] = validate_names\(\[&request.name, &request.category\]\))\?;)'
        'Ok([name, category]) }'
        'impl Wardrobe {'
        Get-OutfitSection "$studio/wardrobe.rs" '(fn (?:isolate_visible|pack_visible)\(.+?)\n    pub fn from_profile\('
        '}'
        if ($Destination.EndsWith('original.rs')) {
            'fn retain(w: &mut Wardrobe) { w.retain_visible() }'
        } else {
            'fn retain(w: &mut Wardrobe) { w.retain_visible().unwrap() }'
        }
        Get-OutfitSection "$studio/outfits.rs" '(impl Wardrobe \{.+?\n\})\n\n#\[cfg\(test\)\]'
        'fn load(out: &mut Wardrobe, outfits: Vec<Outfit>) -> Result<()> {'
        Get-OutfitSection "$studio/wardrobe.rs" 'let outfits: Vec<outfits::Outfit> =\s+serde_json::from_value\(doc\["outfits"\]\.(?:clone|take)\(\)\).map_err\(invalid\)\?;(.+?)\n        \}'
        'Ok(()) }'
    )
    [IO.File]::WriteAllLines($Destination, $methods)
}

$target = 'x86_64-pc-windows-msvc'
$rust = (Resolve-Path -LiteralPath "$PSScriptRoot/../../native/rust").ProviderPath
$deps = (Resolve-Path -LiteralPath "$ReferenceTarget/$target/release/deps").ProviderPath
$glam = @(Get-ChildItem -LiteralPath $deps -File -Filter 'libglam-*.rlib')
if ($glam.Count -ne 1) { throw 'Expected one glam rlib in the isolated reference target.' }
$temp = Join-Path ([IO.Path]::GetTempPath()) ('assdrip-outfits-' + [guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory -Path $temp
try {
    foreach ($name in 'ad_core.dll', 'ad_core.lib') {
        Copy-Item -LiteralPath (Join-Path $CoreDir $name) -Destination $temp
    }
    Write-Output "ad_core.dll SHA256=$((Get-FileHash -LiteralPath "$temp/ad_core.dll").Hash)"
    Write-OutfitMethods $ReferenceRoot "$temp/original.rs"
    Write-OutfitMethods $rust "$temp/candidate.rs"
    Copy-Item -LiteralPath "$rust/differential/outfits.rs" -Destination $temp
    $common = @(
        '+1.97.0', '--edition=2024', '--target', $target, '-O',
        '-L', "dependency=$deps", '-L', "dependency=$temp", '-L', "native=$temp"
    )
    $adapter = @(
        '--crate-name', 'ad_domain', '--crate-type', 'rlib',
        '--extern', "glam=$($glam[0].FullName)", "$rust/crates/ad-domain/src/lib.rs", '-o', "$temp/libad_domain.rlib"
    )
    & rustc @common @adapter
    if ($LASTEXITCODE) { throw 'Failed to build the candidate domain adapter.' }
    $bench = @('--extern', "ad_domain=$temp/libad_domain.rlib", '--test', "$temp/outfits.rs", '-o', "$temp/outfits.exe")
    & rustc @common @bench
    if ($LASTEXITCODE) { throw 'Failed to compile the outfit comparison.' }
    & "$temp/outfits.exe" --test-threads=1 --nocapture
    if ($LASTEXITCODE) { throw "Outfit comparison failed with exit code $LASTEXITCODE" }
}
finally {
    Get-ChildItem -LiteralPath $temp -File -Filter '*.rcgu.o' | ForEach-Object {
        Remove-Item -LiteralPath $_.FullName
    }
    foreach ($name in 'outfits.exe', 'outfits.pdb', 'libad_domain.rlib', 'ad_core.dll', 'ad_core.lib', 'original.rs', 'candidate.rs', 'outfits.rs') {
        [IO.File]::Delete((Join-Path $temp $name))
    }
    if (Get-ChildItem -LiteralPath $temp -Force) {
        Write-Warning "Unexpected build artifacts kept in $temp"
    } else {
        [IO.Directory]::Delete($temp)
    }
}
