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
$desktop = (Get-Item -LiteralPath "$release\assdrip.exe").VersionInfo.ProductVersion
if (!$desktop -or !(Test-Path -LiteralPath "$release\GettingStarted.md" -PathType Leaf)) {
    throw 'Extract the complete AssDrip release before setting up Unreal.'
}
if ((Test-Path -LiteralPath "$release\AssDripEditor") -or (Test-Path -LiteralPath "$release\bundle.json")) {
    throw 'This folder already contains a plugin or manifest. Use a fresh extraction to build another copy.'
}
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

$list = Get-Content -LiteralPath "$PSScriptRoot\plugin-files.txt"
foreach ($relative in $list) {
    $dest = "$release\AssDripEditor\$relative"
    [void][IO.Directory]::CreateDirectory((Split-Path -Parent $dest))
    Copy-Item -LiteralPath "$BuiltPlugin\$relative" -Destination $dest
}
$files = [ordered]@{}
$keys = @('assdrip.exe', 'GettingStarted.md') + @($list | ForEach-Object { "AssDripEditor/$_" })
foreach ($key in $keys) {
    $file = Get-Item -LiteralPath (Join-Path $release $key)
    $payload = [Text.Encoding]::Latin1.GetString([IO.File]::ReadAllBytes($file.FullName))
    foreach ($homePath in @($HOME, $HOME.Replace('\','/'), $HOME.Replace('\','\\'))) {
        $wide = [Text.Encoding]::Latin1.GetString([Text.Encoding]::Unicode.GetBytes($homePath))
        if ($payload.Contains($homePath,[StringComparison]::OrdinalIgnoreCase) -or
            $payload.Contains($wide,[StringComparison]::OrdinalIgnoreCase)) {
            throw "Local build path found in $key. Check compiler path mapping."
        }
    }
    $files[$key] = @{sha256=(Get-FileHash -LiteralPath $file.FullName).Hash.ToLowerInvariant(); bytes=$file.Length}
}
$manifest = [ordered]@{
    format='assdrip.bundle/1'
    desktop=$desktop
    engine="5.9.$($version.PatchVersion)"
    changelist=$version.Changelist
    build_id=$editor.BuildId
    files=$files
}
$manifest | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath "$release\bundle.json" -Encoding utf8NoBOM
& "$release\assdrip.exe" --check-bundle | Out-Host
if ($LASTEXITCODE) { throw 'Incomplete distribution.' }
