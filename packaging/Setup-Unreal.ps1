#Requires -Version 7.2
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Engine,
    [string]$BuiltPlugin,
    [string]$Release = (Split-Path -Parent $PSScriptRoot)
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$release = (Resolve-Path -LiteralPath $Release).Path
if (Test-Path -LiteralPath "$Engine\Engine\Build\Build.version") { $Engine = Join-Path $Engine 'Engine' }
$Engine = (Resolve-Path -LiteralPath $Engine).Path
$version = Get-Content -Raw -LiteralPath "$Engine\Build\Build.version" | ConvertFrom-Json
$editor = Get-Content -Raw -LiteralPath "$Engine\Binaries\Win64\UnrealEditor.modules" | ConvertFrom-Json
if ($version.MajorVersion -ne 5 -or $version.MinorVersion -ne 9) { throw 'Expected UE 5.9.' }
if (!$BuiltPlugin) { $BuiltPlugin = & "$PSScriptRoot\Build-Plugin.ps1" -Engine $Engine }
$BuiltPlugin = (Resolve-Path -LiteralPath $BuiltPlugin).Path
$inputs = Get-Content -Raw -LiteralPath (Join-Path (Split-Path -Parent $BuiltPlugin) 'inputs.json') | ConvertFrom-Json -AsHashtable
$source = Join-Path $root 'unreal\AssDripEditor'
$current = Get-ChildItem -LiteralPath $source -Recurse -File |
    Where-Object { $_.Extension -in '.h','.cpp','.cs','.py','.uplugin' -and $_.FullName -notmatch '[\\/](Intermediate|Saved|Binaries)[\\/]' }
if ($current.Count -ne $inputs.Count) { throw 'Rebuild the plugin. Source file list changed.' }
foreach ($file in $current) {
    $relative = [IO.Path]::GetRelativePath($source, $file.FullName)
    if ($inputs[$relative] -ne (Get-FileHash -LiteralPath $file.FullName).Hash) { throw "Rebuild the plugin. $relative changed." }
}
$module = Get-Content -Raw -LiteralPath "$BuiltPlugin\Binaries\Win64\UnrealEditor.modules" | ConvertFrom-Json
if (!$editor.BuildId -or $module.BuildId -cne $editor.BuildId) { throw 'UE module build ID mismatch' }

& "$PSScriptRoot/Complete-Bundle.ps1" -Release $release -BuiltPlugin $BuiltPlugin `
    -EngineVersion "5.9.$($version.PatchVersion)" -Changelist $version.Changelist -BuildId $editor.BuildId
