#Requires -Version 7.2
<#
.SYNOPSIS
Test native wardrobe assignment in a separate UE 5.9 project and restart the editor.
.DESCRIPTION
Use a trusted local export only. Requires the installed Aera preset.
Leaves the disposable project and both reports under the supplied scratch root.
Use -Resize for a native preview measurement before and after the body edit.
Use -Assembly to additionally require a local production assembly and reload.
The installed preset needs a rig and high resolution textures for Assembly.
These probes do not assess rendered fit, skinning, motion or visual quality.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Export,
    [Parameter(Mandatory)][string]$Installation,
    [Parameter(Mandatory)][string]$Scratch,
    [switch]$Resize,
    [switch]$Assembly
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$from = (Resolve-Path -LiteralPath $Export).Path
$base = (Resolve-Path -LiteralPath $Scratch).Path
$editor = (Resolve-Path -LiteralPath "$Installation/Engine/Binaries/Win64/UnrealEditor.exe").Path
if ($base -eq $from -or $base.StartsWith("$from\", [StringComparison]::OrdinalIgnoreCase) -or
    (Get-Item -LiteralPath $from).LinkType -or (Get-Item -LiteralPath $base).LinkType -or
    (Get-ChildItem -LiteralPath $from -Recurse -Force -Attributes ReparsePoint)) {
    throw 'Use an unrelated scratch folder and an export without links.'
}
$project = Get-Content -LiteralPath "$from/Wardrobe.uproject" -Raw | ConvertFrom-Json
if ($project.EngineAssociation -ne '5.9' -or $project.Plugins.Count -ne 1 -or
    $project.Plugins[0].Name -ne 'MetaHumanCharacter' -or !$project.Plugins[0].Enabled -or
    (Get-ChildItem -LiteralPath "$from/Content" -File -Recurse -Force | Where-Object Extension -NotIn '.uasset','.ubulk','.uexp')) {
    throw 'Expected a native Wardrobe export for UE 5.9.'
}
$folder = Join-Path $base ('Reuse_' + [guid]::NewGuid().ToString('N').Substring(0,12))
$null = New-Item -ItemType Directory -Path $folder
if ((Split-Path (Resolve-Path -LiteralPath $folder).Path -Parent) -ne $base) { throw 'Unexpected scratch root' }
Write-Output "Testing a private copy in $folder"
$mode = if ($Assembly) { 'assembly' } elseif ($Resize) { 'resize' } else { 'assignment' }
Set-Content -LiteralPath "$folder/probe-mode.txt" -Value $mode -Encoding utf8NoBOM
Copy-Item -LiteralPath "$from/Content" -Destination $folder -Recurse -Force
Copy-Item -LiteralPath "$from/wardrobe.json","$PSScriptRoot/ue/wardrobe_reuse.py" -Destination $folder
$null = New-Item -ItemType Directory -Path "$folder/Config"
Copy-Item -LiteralPath "$PSScriptRoot/../packaging/DefaultEngine.ini" -Destination "$folder/Config"
$descriptor = @{ FileVersion=3; EngineAssociation='5.9'; Plugins=@(
    @{Name='MetaHumanCharacter'; Enabled=$true}, @{Name='PythonScriptPlugin'; Enabled=$true}
) }
$descriptor | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath "$folder/Wardrobe.uproject" -Encoding utf8NoBOM
$hashes = @{}
foreach ($item in Get-ChildItem -LiteralPath "$from/Content" -Recurse -Force -File) {
    $relative = [IO.Path]::GetRelativePath($from, $item.FullName)
    $hashes[$relative] = (Get-FileHash -LiteralPath $item.FullName).Hash
}
$previous = $env:PYTHONPATH
try {
    $env:PYTHONPATH = $null
    foreach ($phase in 'apply','reload') {
        $argv = @(
            ('"{0}\Wardrobe.uproject"' -f $folder), '-unattended', '-RenderOffscreen', '-NoP4',
            '-NoSound', '-nosplash', '-NoCrashDialog', '-NoPythonStartupScripts',
            '-DisablePlugins=AssDripEditor', ('-ExecutePythonScript="{0}\wardrobe_reuse.py"' -f $folder)
        )
        $process = Start-Process -FilePath $editor -WorkingDirectory $folder -ArgumentList $argv -WindowStyle Hidden -PassThru
        $waitMs = if ($Assembly) { 1800000 } else { 600000 }
        if (!$process.WaitForExit($waitMs)) { throw "Editor still running in $folder" }
        if (Test-Path -LiteralPath "$folder/$phase.error") { throw (Get-Content -LiteralPath "$folder/$phase.error" -Raw) }
        if ($process.ExitCode -ne 0) { throw "Editor failed with exit code $($process.ExitCode)" }
        $report = Get-Content -LiteralPath "$folder/$phase.json" -Raw | ConvertFrom-Json
        foreach ($relative in $hashes.Keys) {
            if ((Get-FileHash -LiteralPath (Join-Path $folder $relative)).Hash -ne $hashes[$relative]) {
                throw "Exported asset changed in $phase"
            }
        }
        if ($report.mode -ne $mode) { throw "Missing $mode report" }
        Write-Output "$phase checked $($report.dependencies.Count) game packages and $($hashes.Count) unchanged files"
        if ($mode -ne 'assignment') {
            Write-Output "Native preview size $($report.after.auto_size), dimensions in cm $($report.after.span_cm -join ', ')"
        }
    }
    if ($Assembly) {
        if ($report.assembly.status -eq 'BLOCKED') {
            throw "Assembly BLOCKED. $($report.assembly.reason)"
        }
        if ($report.assembly.status -ne 'PASS') { throw 'No reloaded production assembly' }
        Write-Output "Reloaded $($report.assembly.blueprint) with $($report.assembly.mesh)"
    }
} finally {
    $env:PYTHONPATH = $previous
}
