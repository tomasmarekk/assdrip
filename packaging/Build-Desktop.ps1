#Requires -Version 7.2
[CmdletBinding()]
param(
    [string]$TargetDir = "$PSScriptRoot/../target",
    [ValidateRange(1,1024)][int]$Jobs
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$target = [IO.Path]::GetFullPath($TargetDir, $PWD.Path)
$triple = 'x86_64-pc-windows-msvc'
$out = Join-Path $target "$triple/release"
$link = Join-Path $root 'target/link'
$oldPath = $env:PATH
$oldFlags = $env:CARGO_ENCODED_RUSTFLAGS
$oldCL = $env:_CL_
$oldCpu = $env:BLOOD_CPU
$guard = $null
$pinned = Join-Path $env:LOCALAPPDATA 'Blood/toolchains/v0.0.23/bin'
if (!(Get-Command blood -ErrorAction SilentlyContinue) -and (Test-Path -LiteralPath "$pinned/blood.exe")) {
    $env:PATH = "$pinned;$oldPath"
}
Push-Location $root
try {
    # Blood defaults to x86-64-v3. The desktop must also run without AVX2.
    $env:BLOOD_CPU = 'generic'
    if (!$IsWindows -or [Runtime.InteropServices.RuntimeInformation]::ProcessArchitecture -ne 'X64') {
        throw 'Use an x64 PowerShell on Windows.'
    }
    if ((& blood --version) -notmatch '^blood 0\.0\.23( |$)' -or $LASTEXITCODE) {
        throw 'Expected Blood 0.0.23 with the matching standard library.'
    }
    $null = [IO.Directory]::CreateDirectory($link)
    # One package has one link search path, even for an isolated bundle build.
    # Do not let an overlapping build mix libraries or desktop resources.
    $guard = [IO.File]::Open("$link/build.lock", 'OpenOrCreate', 'ReadWrite', 'None')
    $inputs = & "$PSScriptRoot/Get-DesktopInputs.ps1"
    # Local and CI builds both feed the installer. Keep machine paths out
    # of panic locations and native libraries built by Cargo build scripts.
    $flags = @("--remap-path-prefix=$HOME=Build", "--remap-path-prefix=$root=AssDrip",
        "--remap-path-prefix=$($HOME.Replace('\','/'))=Build")
    if ($oldFlags) { $flags = @($oldFlags) + $flags }
    elseif ($env:RUSTFLAGS) { $flags = @($env:RUSTFLAGS -split '\s+' | Where-Object { $_ }) + $flags }
    $env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]31
    $env:_CL_ = "$oldCL /experimental:deterministic `"/pathmap:$HOME=Build`""
    # Build every rlib for the differential suites, omitting standalone inspection APIs.
    $options = @('build','--manifest-path','native/rust/Cargo.toml','--workspace','--no-default-features','--locked',
        '--release','--target',$triple,'--target-dir',$target,'--message-format=json-render-diagnostics')
    if ($Jobs) { $options += @('--jobs', $Jobs) }
    $resources = $null
    $kernel = $null
    $winlib = $null
    $streamLibs = @{}
    # Cargo reports the actual build scripts used, including cached outputs.
    # Never select an arbitrary OUT_DIR left by another build.
    & cargo @options | ForEach-Object {
        $event = $_ | ConvertFrom-Json
        if ($event.reason -eq 'compiler-artifact' -and
            $event.target.name -in 'ad_geometry','ad_motion' -and $event.features -contains 'inspection') {
            throw "Unexpected standalone inspection code in $($event.target.name)."
        }
        # Record the artifacts for the optional Studio stream and GPU tests.
        # Only the desktop's getrandom version is compatible with its API.
        if ($event.reason -eq 'compiler-artifact' -and (
            $event.target.name -in 'glam','bytemuck','serde','serde_json','eframe','tauri',
                'rfd','image','tempfile','pollster' -or
            $event.package_id -match '#getrandom@0\.4\.'
        )) {
            foreach ($artifact in $event.filenames) {
                if ($artifact.EndsWith('.rlib') -and (Split-Path -Parent $artifact) -eq "$out\deps") {
                    $streamLibs[$event.target.name] = Split-Path -Leaf $artifact
                }
            }
        }
        if ($event.reason -eq 'build-script-executed') {
            if ($event.out_dir -match '[/\\]assdrip-[0-9a-f]+[/\\]out$') {
                $resources = Join-Path $event.out_dir 'resource.lib'
            }
            if ($event.out_dir -match '[/\\]ad-domain-[0-9a-f]+[/\\]out$') {
                $kernel = $event.out_dir
            }
            if ($event.package_id -match '#windows_x86_64_msvc@0\.52\.6$') {
                foreach ($path in $event.linked_paths) {
                    if ($path -match '^native=(.+)$') { $winlib = Join-Path $Matches[1] 'windows.0.52.0.lib' }
                }
            }
        }
    }
    if ($LASTEXITCODE) { throw 'Desktop host build failed.' }
    if (!$resources -or !$kernel -or !$winlib) { throw 'Incomplete native link inputs.' }
    & "$PSScriptRoot/../tests/Test-KernelABI.ps1" -Header "$kernel/ad_core.h" | Out-Host
    Copy-Item -LiteralPath "$out/assdrip.lib","$kernel/ad_core.lib","$kernel/ad_core.dll","$kernel/ad_core.h",$winlib -Destination $link -Force
    $stage = Join-Path $out ("desktop-" + [guid]::NewGuid().ToString('N'))
    $null = [IO.Directory]::CreateDirectory($stage)
    & blood build --release -o "$stage/assdrip.exe" | Out-Host
    if ($LASTEXITCODE) { throw 'Blood desktop link failed.' }
    & "$PSScriptRoot/Set-DesktopResources.ps1" -Executable "$stage/assdrip.exe" -Resource $resources
    Copy-Item -LiteralPath "$kernel/ad_core.dll","$kernel/ad_core.lib","$kernel/ad_core.h",$winlib -Destination $stage
    $report = & "$stage/assdrip.exe" --inspect-mesh "$root/tests/fixtures/import/panel.glb" | Out-String
    if ($LASTEXITCODE -or $report -notmatch '6 faces .* 2 parts') { throw 'Desktop import smoke test failed.' }
    # Keep the tested pair and its build-specific import library together.
    # Shared link inputs may belong to another -TargetDir on the next build.
    & "$PSScriptRoot/Get-DesktopInputs.ps1" -Expected $inputs
    $artifacts = [ordered]@{ dependencies = $inputs }
    foreach ($name in 'assdrip.exe','ad_core.dll','ad_core.lib','ad_core.h','windows.0.52.0.lib') {
        $artifacts[$name] = (Get-FileHash -LiteralPath "$stage/$name" -Algorithm SHA256).Hash
    }
    $artifacts | ConvertTo-Json | Set-Content -LiteralPath "$stage/desktop-artifacts.json" -Encoding utf8
    $streamLibs | ConvertTo-Json | Set-Content -LiteralPath "$stage/stream-libs.json" -Encoding utf8
    # Keep a recoverable copy until the executable has also been replaced.
    # A running application may lock either destination independently.
    $previous = "$stage/previous.dll"
    $hadKernel = [IO.File]::Exists("$out/ad_core.dll")
    if ($hadKernel) {
        [IO.File]::Replace("$stage/ad_core.dll", "$out/ad_core.dll", $previous)
    } else {
        [IO.File]::Move("$stage/ad_core.dll", "$out/ad_core.dll")
    }
    try {
        [IO.File]::Move("$stage/assdrip.exe", "$out/assdrip.exe", $true)
    } catch {
        if ($hadKernel) {
            [IO.File]::Move($previous, "$out/ad_core.dll", $true)
        } else {
            [IO.File]::Move("$out/ad_core.dll", "$stage/ad_core.dll")
        }
        throw
    }
    if ($hadKernel) { [IO.File]::Delete($previous) }
    foreach ($name in 'ad_core.lib','ad_core.h','windows.0.52.0.lib','stream-libs.json','desktop-artifacts.json') {
        [IO.File]::Move("$stage/$name", "$out/$name", $true)
    }
    [IO.Directory]::Delete($stage)
    Write-Output (Join-Path $out 'assdrip.exe')
} finally {
    if ($guard) { $guard.Dispose() }
    $env:CARGO_ENCODED_RUSTFLAGS = $oldFlags
    $env:_CL_ = $oldCL
    $env:BLOOD_CPU = $oldCpu
    Pop-Location
    $env:PATH = $oldPath
}
