#Requires -Version 7.2
<#
.SYNOPSIS
Compare Windows accessibility trees in the two desktop builds.
.DESCRIPTION
Run on an interactive Windows desktop with WebView2. Pass the optional
directory of a trusted, disposable test wardrobe containing a fitted garment
to repeat the comparison after loading. Both builds receive separate copies.
Use -Playback with a multi-frame clip to test stepping, playing, pausing
and returning to the reference pose on both copies.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)] [string]$Reference,
    [string]$Candidate = "$PSScriptRoot/../../target/x86_64-pc-windows-msvc/release/assdrip.exe",
    [string]$Wardrobe,
    [switch]$Playback
)
$ErrorActionPreference = 'Stop'
if ($Playback -and !$Wardrobe) { throw 'Playback requires a wardrobe with a motion clip.' }
$launch = Join-Path $PSScriptRoot '../Test-Studio.ps1'
if ((Get-FileHash -LiteralPath $Reference).Hash -eq (Get-FileHash -LiteralPath $Candidate).Hash) {
    throw 'The reference and candidate executables must be distinct.'
}
$modes = @('Home')
if ($Wardrobe) { $modes += 'Wardrobe' }
foreach ($mode in $modes) {
    $options = @{ Controls = $true }
    if ($mode -eq 'Wardrobe') {
        $options.Wardrobe = $Wardrobe
        $options.Playback = $Playback
    }
    $before = (& $launch -Executable $Reference @options).controls
    $after = (& $launch -Executable $Candidate @options).controls
    if (!$before.sha256 -or $before.sha256 -cne $after.sha256) {
        throw "The $mode accessibility trees differ ($($before.nodes) and $($after.nodes) nodes)."
    }
    "$mode matched $($before.nodes) controls including $($before.buttons) buttons."
    if ($mode -eq 'Wardrobe' -and $Playback) { 'Both timelines stepped, played, paused and returned to the reference pose.' }
}
