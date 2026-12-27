#Requires -Version 7.2
# Detect stale or mixed build outputs before a test or a packaging step.
# This is a local consistency check. It cannot authenticate the publisher.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Release,
    [Parameter(Mandatory)][string]$Destination,
    [Parameter(Mandatory)][ValidateSet('Desktop', 'Kernel')][string]$Pair,
    [string]$Executable
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$source = (Resolve-Path -LiteralPath $Release).ProviderPath
$target = (Resolve-Path -LiteralPath $Destination).ProviderPath
$hashes = Get-Content -Raw -LiteralPath "$source/desktop-artifacts.json" | ConvertFrom-Json -AsHashtable
if ($Pair -eq 'Desktop') {
    & "$PSScriptRoot/Get-DesktopInputs.ps1" -Expected $hashes['dependencies']
}
$companion = if ($Pair -eq 'Desktop') { 'assdrip.exe' } else { 'ad_core.lib' }
foreach ($name in 'ad_core.dll', $companion) {
    $expected = $hashes[$name]
    if ($expected -cnotmatch '^[A-F0-9]{64}$') { throw "Missing build checksum for $name." }
    $copy = Join-Path $target $name
    $inputFile = if ($name -eq 'assdrip.exe' -and $Executable) {
        (Get-Item -LiteralPath $Executable).FullName
    } else {
        Join-Path $source $name
    }
    [IO.File]::Copy($inputFile, $copy)
    if ((Get-FileHash -LiteralPath $copy -Algorithm SHA256).Hash -cne $expected) {
        throw "The $name file differs from the tested build. Run Build-Desktop.ps1 again."
    }
}
