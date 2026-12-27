#Requires -Version 7.2
<#
.SYNOPSIS
Compare the original webview decoder with the raw Blood validator on Windows x64.
.DESCRIPTION
Node strips TypeScript annotations from the trusted reference function.
No UI packages are installed or loaded. The optional capture must be a valid
version 2 preview from an isolated UE session and remains read-only.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)] [string] $ReferenceRoot,
    [string] $CoreDir = (Join-Path $PSScriptRoot '../../target/link'),
    [string] $Capture
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path "$PSScriptRoot/../..").ProviderPath
$decoder = (Resolve-Path -LiteralPath "$ReferenceRoot/apps/assdrip/ui/src/body-preview.ts").ProviderPath
$parent = [IO.Path]::GetTempPath()
$tmp = Join-Path $parent ('assdrip-body-' + [guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory -Path $tmp
try {
    foreach ($ext in 'lib','dll','h') {
        Copy-Item -LiteralPath "$CoreDir/ad_core.$ext" -Destination $tmp
    }
    $tag = (Get-FileHash -LiteralPath "$tmp/ad_core.h").Hash.Substring(0,16)
    Write-Output "ad_core.dll SHA256=$((Get-FileHash -LiteralPath "$tmp/ad_core.dll").Hash) ABI=$tag"
    Write-Output "decoder SHA256=$((Get-FileHash -LiteralPath $decoder).Hash)"
    $runner = "$tmp/compare.exe"
    & rustc +1.97.0 --edition=2024 --target x86_64-pc-windows-msvc -O -L "native=$tmp" "$root/native/rust/differential/body_preview.rs" -o $runner
    if ($LASTEXITCODE) { throw 'Comparison runner build failed.' }
    $module = Join-Path $tmp 'decode.mts'
    $decode = [regex]::Matches([IO.File]::ReadAllText($decoder), '(?ms)^export function decodeFrame\(.*?^\}\r?$')
    if ($decode.Count -ne 1) { throw 'Expected exactly one reference decodeFrame.' }
    [IO.File]::WriteAllText($module, $decode[0].Value)
    $inputs = @($module, "$root/tests/fixtures", $runner, $tag)
    if ($Capture) {
        $item = Get-Item -LiteralPath $Capture
        if ($item.LinkType -or $item.PSIsContainer -or $item.Length -gt (32MB)) {
            throw 'Invalid private preview input.'
        }
        $inputs += $item.FullName
    }
    & node --experimental-strip-types "$PSScriptRoot/body-preview.mjs" @inputs
    if ($LASTEXITCODE) { throw 'Body preview comparison failed.' }
} finally {
    foreach ($file in 'compare.exe','compare.pdb','ad_core.dll','ad_core.lib','ad_core.h','decode.mts') {
        [IO.File]::Delete((Join-Path $tmp $file))
    }
    if (Get-ChildItem -LiteralPath $tmp -Force) {
        Write-Warning "Unexpected build artifacts kept in $tmp"
    } else {
        [IO.Directory]::Delete($tmp)
    }
}
