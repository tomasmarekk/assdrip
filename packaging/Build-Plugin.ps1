#Requires -Version 7.2
[CmdletBinding()]
param([Parameter(Mandatory)][string]$Engine)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$Engine = (Resolve-Path -LiteralPath $Engine).Path
$version = Get-Content -Raw -LiteralPath "$Engine\Build\Build.version" | ConvertFrom-Json
if ($version.MajorVersion -ne 5 -or $version.MinorVersion -ne 9) { throw 'Expected the UE 5.9 Engine folder.' }
$uat = "$Engine\Build\BatchFiles\RunUAT.bat"
if (!(Test-Path -LiteralPath $uat -PathType Leaf)) { throw "RunUAT not found in $Engine" }

# BuildPlugin empties its destination. Always give it a unique, unused directory.
$work = Join-Path "$root\target\plugin" ([guid]::NewGuid().ToString('N').Substring(0,12))
$inputDir = Join-Path $work 'Input\AssDripEditor'
$output = Join-Path $work 'Built'
$source = Join-Path $root 'unreal\AssDripEditor'
New-Item -ItemType Directory -Path $inputDir | Out-Null
$inputs = Get-ChildItem -LiteralPath $source -Recurse -File |
    Where-Object { $_.Extension -in '.h','.cpp','.cs','.py','.uplugin' -and $_.FullName -notmatch '[\\/](Intermediate|Saved|Binaries)[\\/]' }
$hashes = [ordered]@{}
foreach ($file in $inputs) {
    $relative = [IO.Path]::GetRelativePath($source, $file.FullName)
    $hashes[$relative] = (Get-FileHash -LiteralPath $file.FullName).Hash
    $dest = Join-Path $inputDir $relative
    [void][IO.Directory]::CreateDirectory((Split-Path -Parent $dest))
    Copy-Item -LiteralPath $file.FullName -Destination $dest
}
if (Test-Path -LiteralPath $output) { throw 'Build directory already exists' }
Write-Host "Building an editor plugin in $work"
$previousUBT = $env:UBT_EXTRA_ARGS
try {
    # UBT clears CL and _CL_. Use the target's own compiler argument channel.
    $pathMap = "/pathmap:$HOME=Build"
    if ($pathMap -match '\s') { $pathMap = '\\"' + $pathMap + '\\"' }
    $env:UBT_EXTRA_ARGS = "$previousUBT -MaxParallelActions=3 -CompilerArguments=`"/experimental:deterministic /wd5049 $pathMap`""
    & $uat BuildPlugin "-Plugin=$inputDir\AssDripEditor.uplugin" "-Package=$output" -HostPlatforms=Win64 -TargetPlatforms=Win64 -NoP4 -UTF8Output *> "$work\build.log"
} finally {
    $env:UBT_EXTRA_ARGS = $previousUBT
}
if ($LASTEXITCODE) {
    Get-Content "$work\build.log" -Tail 30 | Out-Host
    throw "UE BuildPlugin failed. See $work\build.log"
}
$hashes | ConvertTo-Json | Set-Content -Encoding utf8NoBOM -LiteralPath "$work\inputs.json"
Write-Output $output
