#Requires -Version 7.2
<#
.SYNOPSIS
Create two real body profiles, fit one test dress at both sizes and export one native UE 5.9 outfit.
.DESCRIPTION
Use a trusted, unpacked portable build and its matching release test executable.
The installed presets must include Jelena and Ada. Garment is the licensed GLB
used in the local dress workflow test. The test writes to a new scratch folder
and leaves the paired Studio there. Moving it invalidates its capture identity.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Bundle,
    [Parameter(Mandatory)][string]$TestExecutable,
    [Parameter(Mandatory)][string]$Installation,
    [Parameter(Mandatory)][string]$Garment,
    [Parameter(Mandatory)][string]$Scratch
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$source = [IO.Path]::TrimEndingDirectorySeparator((Resolve-Path -LiteralPath $Bundle).ProviderPath)
$base = [IO.Path]::TrimEndingDirectorySeparator((Resolve-Path -LiteralPath $Scratch).ProviderPath)
$runner = (Resolve-Path -LiteralPath $TestExecutable).ProviderPath
$engine = (Resolve-Path -LiteralPath $Installation).ProviderPath
$inputFile = (Resolve-Path -LiteralPath $Garment).ProviderPath
foreach ($directory in $source, $base) {
    $item = Get-Item -LiteralPath $directory -Force
    if (!$item.PSIsContainer) { throw 'Expected a directory' }
    while ($null -ne $item) {
        if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Use ordinary directories without links' }
        $item = $item.Parent
    }
}
$prefix = $source.TrimEnd('\') + '\'
if ($base -eq $source -or $base.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase) -or
    (Get-ChildItem -LiteralPath $source -Recurse -Force -Attributes ReparsePoint)) {
    throw 'Use an unrelated scratch folder and an unpacked bundle without links.'
}
foreach ($file in "$engine/Engine/Binaries/Win64/UnrealEditor.exe", "$source/bundle.json",
        "$source/assdrip.exe", "$source/ad_core.dll", "$source/GettingStarted.md",
        "$source/AssDripEditor/AssDripEditor.uplugin", $runner, $inputFile) {
    if (!(Test-Path -LiteralPath $file -PathType Leaf)) { throw "Missing $file" }
}
$kernel = (Get-FileHash -LiteralPath "$source/ad_core.dll").Hash
if ((Get-FileHash -LiteralPath (Join-Path (Split-Path $runner) 'ad_core.dll')).Hash -cne $kernel) {
    throw 'Use the same kernel beside the test executable and the desktop.'
}
$original = (Get-FileHash -LiteralPath $inputFile).Hash
$files = @(Get-ChildItem -LiteralPath "$source/AssDripEditor" -File -Recurse -Force)
$root = Join-Path $base ('Sizes_' + [guid]::NewGuid().ToString('N').Substring(0,12))
$null = New-Item -Path $root -ItemType Directory
if ((Split-Path (Resolve-Path -LiteralPath $root).Path) -ne $base) { throw 'Unexpected scratch root' }
$runtime = Join-Path $root 'Bundle'
$null = [IO.Directory]::CreateDirectory($runtime)
foreach ($name in 'assdrip.exe','ad_core.dll','GettingStarted.md','bundle.json') {
    [IO.File]::Copy((Join-Path $source $name), (Join-Path $runtime $name), $false)
}
foreach ($file in $files) {
    $target = Join-Path $runtime ([IO.Path]::GetRelativePath($source, $file.FullName))
    $null = [IO.Directory]::CreateDirectory((Split-Path $target))
    [IO.File]::Copy($file.FullName, $target, $false)
}
$test = Join-Path $runtime 'wardrobe-tests.exe'
[IO.File]::Copy($runner, $test, $false)
$homeDir = Join-Path $root 'Home'
$vars = @{
    ASSDRIP_HOME=$homeDir
    ASSDRIP_QA_ENGINE=$engine
    ASSDRIP_QA_GARMENT=$inputFile
    ASSDRIP_QA_OUTPUT=(Join-Path $root 'Output')
    ASSDRIP_QA_WARDROBE=(Join-Path $root 'Output/Wardrobe/wardrobe.adwardrobe')
    ASSDRIP_QA_FABRIC=(Join-Path $root 'Fabric')
    ASSDRIP_QA_SIZE=(Join-Path $root 'Size')
}
# Read both streams concurrently and wait for the real exit status of the GUI executable.
function Invoke-FittedStage([string]$Name, [string]$Program, [string[]]$Arguments) {
    $info = [Diagnostics.ProcessStartInfo]::new()
    $info.FileName = $Program
    $info.WorkingDirectory = $root
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    foreach ($key in @($info.Environment.Keys)) {
        if ($key -like 'ASSDRIP_QA_*') { $null = $info.Environment.Remove($key) }
    }
    foreach ($key in $vars.Keys) { $info.Environment[$key] = $vars[$key] }
    foreach ($arg in $Arguments) { $info.ArgumentList.Add($arg) }
    $child = [Diagnostics.Process]::Start($info)
    try {
        $stdout = $child.StandardOutput.ReadToEndAsync()
        $stderr = $child.StandardError.ReadToEndAsync()
        if (!$child.WaitForExit(1800000)) { throw "$Name still running in $root" }
        $log = Join-Path $root "$Name.log"
        Set-Content -LiteralPath $log -Value @($stdout.Result, $stderr.Result)
        if ($child.ExitCode -ne 0) { throw "$Name failed with exit code $($child.ExitCode). See $log" }
        if ($Program -eq $test -and $stdout.Result -notmatch 'test result: ok\. 1 passed; 0 failed') {
            throw "Expected one test. See $log"
        }
    } finally {
        $child.Dispose()
    }
}
function Invoke-DressTest([string]$Name) {
    Invoke-FittedStage $Name $test @('--ignored', '--exact', "studio::wardrobe::tests::$Name", '--nocapture')
}
Write-Host "Capturing into $root"
Invoke-DressTest 'capture_sizes_in_one_studio'
$cards = @(Get-ChildItem -LiteralPath "$homeDir/Bodies" -Directory | ForEach-Object {
    Get-Content -LiteralPath (Join-Path $_.FullName 'card.json') -Raw | ConvertFrom-Json
})
if ($cards.Count -ne 2 -or @($cards | Where-Object name -eq 'Jelena').Count -ne 1 -or
    @($cards | Where-Object name -eq 'Ada').Count -ne 1) { throw 'Expected both captured profiles' }
$vars.ASSDRIP_QA_HASH = ($cards | Where-Object name -eq 'Jelena').hash
$vars.ASSDRIP_QA_OTHER = ($cards | Where-Object name -eq 'Ada').hash
if ($vars.ASSDRIP_QA_HASH -eq $vars.ASSDRIP_QA_OTHER) { throw 'Expected two distinct profiles' }
Invoke-DressTest 'dress_workflow'
Invoke-DressTest 'resize_dress_workflow'
$export = Join-Path $root 'Native'
Invoke-FittedStage 'export' "$runtime/assdrip.exe" @(
    '--export-wardrobe', "$root/Fabric/Wardrobe/wardrobe.adwardrobe", $export,
    '--sizes', "$root/Size/Wardrobe/wardrobe.adwardrobe"
)
$manifest = Get-Content -LiteralPath "$export/wardrobe.json" -Raw | ConvertFrom-Json
$jobs = @(Get-ChildItem -LiteralPath "$homeDir/Studios" -Filter 'manifest.json' -Recurse -File |
    Where-Object FullName -like '*\Saved\AssDrip\jobs\*\manifest.json')
if ($jobs.Count -ne 1) { throw 'Expected a single outfit job' }
$job = Get-Content -LiteralPath $jobs[0].FullName -Raw | ConvertFrom-Json
$result = Get-Content -LiteralPath (Join-Path $jobs[0].DirectoryName 'result.json') -Raw | ConvertFrom-Json
if ($job.mode -ne 'parametric' -or $job.sources.Count -ne 2 -or
    $job.sources[0].profile.sha256 -cne $vars.ASSDRIP_QA_HASH -or
    $job.sources[1].profile.sha256 -cne $vars.ASSDRIP_QA_OTHER -or
    $result.mode -ne $job.mode -or $result.job_id -ne $job.job_id -or
    $result.manifest_sha256 -ne (Get-FileHash -LiteralPath $jobs[0].FullName).Hash -or
    $result.status -notin 'staged','verified') { throw 'The parametric job or its receipt does not match' }
$assets = @(Get-ChildItem -LiteralPath "$export/Content" -Filter '*.uasset' -File -Recurse)
if ($manifest.wardrobe -isnot [array] -or $manifest.wardrobe.Count -ne 1 -or
    $manifest.wardrobe[0] -isnot [string] -or
    !(Test-Path -LiteralPath "$export/Wardrobe.uproject" -PathType Leaf)) { throw 'Missing wardrobe' }
foreach ($pattern in 'WI_*', 'OA_*', 'CA_*_Size01', 'CA_*_Size02') {
    if (@($assets | Where-Object BaseName -like $pattern).Count -ne 1) { throw "Expected exactly one $pattern" }
}
if (@($assets | Where-Object BaseName -like 'CA_*').Count -ne 2) { throw 'Expected exactly two cloth assets' }
$item = $assets | Where-Object BaseName -like 'WI_*'
$relative = [IO.Path]::GetRelativePath("$export/Content", $item.FullName)
$package = '/Game/' + [IO.Path]::ChangeExtension($relative, [NullString]::Value).Replace('\','/')
if ($manifest.wardrobe[0] -cne $package) { throw 'Wardrobe item path mismatch' }
if ((Get-FileHash -LiteralPath $inputFile).Hash -cne $original) { throw 'The input garment changed' }
Write-Host "One wardrobe item and two sizes across $($assets.Count) native assets."
Write-Output $export
