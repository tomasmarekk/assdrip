#Requires -Version 7.2
[CmdletBinding()]
param(
    [Parameter(Mandatory)] [string]$Reference,
    [string]$Candidate,
    [Parameter(Mandatory)] [string]$Fixtures,
    [ValidateRange(1,100)] [int]$Rounds = 11,
    [switch]$Snapshot
)
$ErrorActionPreference = 'Stop'
if (!$IsWindows -or [IntPtr]::Size -ne 8) { throw 'Expected Windows x64.' }
if (!('AssDripCounters' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class AssDripCounters {
    [DllImport("kernel32.dll", SetLastError=true)]
    static extern bool K32GetProcessMemoryInfo(IntPtr process, [Out] byte[] counters, int size);
    public static long Peak(IntPtr process) {
        // PROCESS_MEMORY_COUNTERS on Win64, PeakWorkingSetSize follows cb and PageFaultCount.
        byte[] counters = new byte[80];
        if (!K32GetProcessMemoryInfo(process, counters, counters.Length))
            throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error());
        return BitConverter.ToInt64(counters, 8);
    }
}
'@
}
$paths = @((Resolve-Path -LiteralPath $Reference).Path)
if ($Candidate) { $paths += (Resolve-Path -LiteralPath $Candidate).Path }
$runDir = Join-Path ([IO.Path]::GetTempPath()) ("assdrip-check-" + [guid]::NewGuid().ToString("N"))
$null = New-Item -ItemType Directory -Path $runDir
$inputs = Join-Path $runDir 'Příliš žluťoučký'
Copy-Item -LiteralPath (Resolve-Path -LiteralPath $Fixtures).Path -Destination $inputs -Recurse
$checks = [ordered]@{
    result = @('--read-result','fixed/result.json')
    obj = @('--inspect-mesh','import/panel.obj')
    gltf = @('--inspect-mesh','import/panel.gltf')
    glb = @('--inspect-mesh','import/panel.glb')
    fbx = @('--inspect-mesh','import/panel.fbx')
    scan = @('--scan-motion','fixed/manifest.json')
    bad = @('--inspect-mesh')
    badSizes = @('--export-wardrobe','missing','out','--opaque','--visible-only','--sizes')
    badInput = @('--inspect-mesh','bad.glb')
    badOpacity = @('--home','--opacity','NaN')
    badLight = @('--home','--light','180.1')
    badPart = @('--home','--solo','0')
    badSection = @('--home','--section','w','0')
    badGizmo = @('--home','--gizmo','scaleXYZ')
}
[IO.File]::WriteAllBytes((Join-Path $inputs 'bad.glb'),[byte[]](103,108,84,70,2,0,0,0,255,255,255,255))
if ($Snapshot) {
    $checks.snapshot = @('fixed/manifest.json','--snapshot','frame.png','30')
    $checks.snapshotHome = @('--home','--snapshot','frame.png','0')
    $checks.snapshotView = @('fixed/manifest.json','--section','z','1','--gizmo','move','--snapshot','frame.png','0')
    $checks.badEmptyView = @('--home','--section','z','1','--gizmo','move','--snapshot','frame.png','0')
}
function Get-InputIdentity {
    Get-ChildItem -LiteralPath $inputs -Recurse -File | Sort-Object FullName | ForEach-Object {
        $_.FullName.Substring($inputs.Length) + '=' + (Get-FileHash -LiteralPath $_.FullName).Hash
    }
}
$identity = Get-InputIdentity
$expected = @{}
foreach ($name in $checks.Keys) {
    $count = if ($name.StartsWith('bad') -or $name.StartsWith('snapshot')) { 1 } else { $Rounds }
    for ($i=0; $i -le $count; $i++) {
        for ($turn=0; $turn -lt $paths.Count; $turn++) {
            $variant = ($turn + $i) % $paths.Count
            $folder = Join-Path $runDir "$name-$i-$variant"
            $null = New-Item -ItemType Directory -Path $folder
            $start = [Diagnostics.ProcessStartInfo]::new($paths[$variant])
            $start.WorkingDirectory = $folder
            $start.Environment['ASSDRIP_HOME'] = $folder
            $start.UseShellExecute = $false
            $start.CreateNoWindow = $true
            $start.RedirectStandardOutput = $true
            $start.RedirectStandardError = $true
            $start.StandardOutputEncoding = $start.StandardErrorEncoding = [Text.Encoding]::UTF8
            foreach ($arg in $checks[$name]) {
                if ($arg -match '^(fixed/|import/|bad.glb$)') { $arg = Join-Path $inputs $arg }
                $start.ArgumentList.Add($arg)
            }
            $watch = [Diagnostics.Stopwatch]::StartNew()
            $p = [Diagnostics.Process]::Start($start)
            try {
                $logs = $p.StandardOutput.ReadToEndAsync()
                $errors = $p.StandardError.ReadToEndAsync()
                if (!$p.WaitForExit(60000)) { $p.Kill(); throw "Timeout for $name" }
                $ms = $watch.Elapsed.TotalMilliseconds
                $cpu = $p.TotalProcessorTime.TotalMilliseconds
                $peak = [AssDripCounters]::Peak($p.Handle)
                $exit = $p.ExitCode
                $output = $logs.GetAwaiter().GetResult()
                $err = $errors.GetAwaiter().GetResult()
            } finally { $p.Dispose() }
            if ($exit -ne [int]($name.StartsWith('bad'))) { throw "$name exited $exit, $err" }
            if ($name -eq 'scan' -and $output -notmatch 'frames=31 ') { throw 'Incomplete motion scan' }
            if ($name -in @('obj','glb','gltf','fbx') -and $output -notmatch '6 faces .* 2 parts') { throw 'Unexpected mesh' }
            $files = @(Get-ChildItem -Recurse -LiteralPath $folder -File | ForEach-Object {
                $_.FullName.Substring($folder.Length) + '=' + (Get-FileHash -LiteralPath $_.FullName).Hash
            })
            if ($name.StartsWith('snapshot') -and !(Test-Path -LiteralPath (Join-Path $folder 'frame.png'))) { throw 'Missing frame' }
            $normalized = $output -replace 'elapsed_ms=\d+', 'elapsed_ms=*'
            $signature = @($exit,$normalized,$err,$files) | ConvertTo-Json -Compress
            if ($expected.ContainsKey($name) -and $signature -cne $expected[$name]) { throw "Different result for $name ($i/$variant)" }
            $expected[$name] = $signature
            if ($i) {
                [pscustomobject]@{ variant=$variant; operation=$name; round=$i; ms=$ms; cpu_ms=$cpu; peak_bytes=$peak; exit=$exit; output_bytes=[Text.Encoding]::UTF8.GetByteCount($output) }
            }
        }
    }
}
if (Compare-Object $identity (Get-InputIdentity)) { throw 'Input fixtures changed' }
if ((Resolve-Path -LiteralPath $runDir).Path -ne $runDir -or
    (Split-Path -Parent $runDir) -ne [IO.Path]::TrimEndingDirectorySeparator([IO.Path]::GetTempPath()) -or
    (Split-Path -Leaf $runDir) -notmatch '^assdrip-check-[0-9a-f]{32}$') {
    throw 'Unexpected scratch directory'
}
Remove-Item -LiteralPath $runDir -Recurse -Force
