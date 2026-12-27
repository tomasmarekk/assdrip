#Requires -Version 7.2
<#
.SYNOPSIS
Compare ADG1 validation and PNG trimming against an original Rust checkout.
.DESCRIPTION
Compiles only the test and the two original functions with rustc. Use trusted
reference sources and an ad_core.dll with its matching import library.
The optional -GroomFile adds a local timing sample, read without modification.
The default cases are generated in memory and require no private assets.
.EXAMPLE
./tests/differential/Test-Appearance.ps1 -ReferenceRoot ../reference
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)] [string]$ReferenceRoot,
    [string]$CoreDir = (Join-Path $PSScriptRoot '../../target/link'),
    [string]$GroomFile
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$test = (Resolve-Path -LiteralPath "$PSScriptRoot/../../native/rust/differential/appearance.rs").ProviderPath
$source = (Resolve-Path -LiteralPath "$ReferenceRoot/apps/assdrip/src/studio/preview.rs").ProviderPath
$preview = [IO.File]::ReadAllText($source)
function Get-PreviewSection([string]$Pattern) {
    $section = [regex]::Matches($preview, $Pattern)
    if ($section.Count -ne 1) { throw "Expected a unique reference section matching $Pattern" }
    $section[0].Value
}
# The two functions end at unindented closing braces in the reference.
$reference = @(
    Get-PreviewSection '(?m)^const MAX_GROOM: [^\r\n]+;'
    Get-PreviewSection '(?ms)^fn validate_groom\(.*?^\}'
    Get-PreviewSection '(?ms)^fn trim_png\(.*?^\}'
)
$sample = @()
if ($PSBoundParameters.ContainsKey('GroomFile')) {
    $file = Get-Item -LiteralPath $GroomFile
    if ($file -isnot [IO.FileInfo] -or $file.Extension -ne '.adg' -or
        $file.Attributes.HasFlag([IO.FileAttributes]::ReparsePoint)) {
        throw 'GroomFile must be a regular .adg file.'
    }
    $sample = @($file.FullName)
}
$temp = Join-Path ([IO.Path]::GetTempPath()) ('assdrip-appearance-' + [guid]::NewGuid().ToString('N'))
$previous = $env:AD_PREVIEW_REFERENCE
$null = New-Item -ItemType Directory -Path $temp
try {
    Copy-Item -LiteralPath "$CoreDir/ad_core.dll","$CoreDir/ad_core.lib" -Destination $temp
    Write-Output "ad_core.dll SHA256=$((Get-FileHash -LiteralPath "$temp/ad_core.dll").Hash)"
    $env:AD_PREVIEW_REFERENCE = Join-Path $temp 'reference.rs'
    [IO.File]::WriteAllLines($env:AD_PREVIEW_REFERENCE, $reference)
    & rustc +1.97.0 --edition=2024 --target x86_64-pc-windows-msvc -O -L "native=$temp" $test -o "$temp/appearance.exe"
    if ($LASTEXITCODE) { throw 'Could not compile the appearance comparison.' }
    & "$temp/appearance.exe" @sample
    if ($LASTEXITCODE) { throw 'Appearance comparison failed.' }
} finally {
    $env:AD_PREVIEW_REFERENCE = $previous
    foreach ($name in 'appearance.exe','appearance.pdb','ad_core.dll','ad_core.lib','reference.rs') {
        [IO.File]::Delete((Join-Path $temp $name))
    }
    Get-ChildItem -LiteralPath $temp -File -Filter '*.rcgu.o' | ForEach-Object { Remove-Item -LiteralPath $_.FullName }
    if (Get-ChildItem -LiteralPath $temp -Force) { Write-Warning "Unexpected build artifacts kept in $temp" }
    else { [IO.Directory]::Delete($temp) }
}
