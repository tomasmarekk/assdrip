#Requires -Version 7.2
# Use Git's normalized blobs so Windows checkout line endings do not affect the pin.
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$plugin = 'unreal/AssDripEditor'
$changes = & git -C $root ls-files --modified --others --exclude-standard -- $plugin
if ($LASTEXITCODE -or $changes) { throw 'Stage all editor source changes before packaging.' }
$tree = & git -C $root write-tree "--prefix=$plugin/"
if ($LASTEXITCODE -or !$tree) { throw 'Cannot identify the staged editor sources.' }
Write-Output $tree
