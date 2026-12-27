#Requires -Version 7.2
# Check the actual release artifacts and reject a stale pair in either role.
[CmdletBinding()]
param([string]$Release = "$PSScriptRoot/../target/x86_64-pc-windows-msvc/release")
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

# The entry point calls a Rust static library. The kernel DLL's generated
# header does not include that reverse call. Check each record in order,
# including names, because swapping equal-width fields changes CLI semantics.
$hostSource = "$PSScriptRoot/../native/rust/apps/assdrip/src"
$bloodSource = "$PSScriptRoot/../src"
$editor = Get-Content -Raw -LiteralPath "$bloodSource/editor.blood"
$adapter = Get-Content -Raw -LiteralPath "$hostSource/editor_args.rs"
$editor += Get-Content -Raw -LiteralPath "$bloodSource/launch.blood"
$adapter += Get-Content -Raw -LiteralPath "$hostSource/desktop.rs"
foreach ($record in 'EditorPlan','EditorPair','DesktopPlan') {
    if ($editor -cnotmatch "(?s)@repr\(C\)\s*(?:@derive\(Copy\)\s*)?priv struct $record\s*\{([^}]+)\}") {
        throw "Missing Blood C record $record."
    }
    $keys = foreach ($line in ($Matches[1].Trim() -split '\r?\n')) {
        if ($line -cnotmatch '^\s*priv (\w+):\s*([^=]+?)(?:\s*=.*)?$') {
            throw "Unexpected Blood field in $record."
        }
        "$($Matches[1]):$($Matches[2] -creplace '\s','' -creplace '^bool$','u8')"
    }
    if ($adapter -cnotmatch "(?s)#\[repr\(C\)\]\s*(?:#\[cfg_attr\([^\]]+\)\]\s*)?pub\(super\) struct $record\s*\{([^}]+)\}") {
        throw "Missing Rust C record $record."
    }
    $fields = foreach ($line in ($Matches[1].Trim() -split '\r?\n')) {
        if ($line -cnotmatch '^\s*(?:pub\(super\) )?(\w+):\s*([^,]+),$') {
            throw "Unexpected Rust field in $record."
        }
        "$($Matches[1]):$($Matches[2] -creplace '\s','' -creplace '\busize\b','u64')"
    }
    if (($keys -join ',') -cne ($fields -join ',')) { throw "Blood and Rust disagree on $record." }
}
# These tags share a byte array. A matching layout alone cannot detect two
# operations exchanging their codes.
if ($editor -cnotmatch 'priv fn enqueue\([^{}]+\)\s*\{\s*plan\.steps\[at\] = match step\s*\{([^}]+)\}') {
    throw 'Missing Blood editor step codes.'
}
$steps = [regex]::Matches($Matches[1], '\.(\w+)\s*=>\s*(\d+),')
if ($adapter -cnotmatch 'pub\(super\) enum Step\(u8\)\s*\{([^}]+)\}') {
    throw 'Missing Rust editor step codes.'
}
$tags = [regex]::Matches($Matches[1], '(\w+)\s*=>\s*(\d+),')
if ($steps.Count -ne 32 -or $tags.Count -ne $steps.Count) { throw 'Check editor step count.' }
$seen = [Collections.Generic.HashSet[byte]]::new()
foreach ($step in $steps) {
    $name = $step.Groups[1].Value
    $code = [byte]$step.Groups[2].Value
    $tag = @($tags | Where-Object { $_.Groups[1].Value -ceq $name })
    if (!$code -or !$seen.Add($code) -or $tag.Count -ne 1 -or [byte]$tag[0].Groups[2].Value -ne $code) {
        throw "Inconsistent editor step $name."
    }
}
$launch = Get-Content -Raw -LiteralPath "$bloodSource/launch.blood"
$studio = Get-Content -Raw -LiteralPath "$hostSource/studio/mod.rs"
$ops = [regex]::Matches($launch, 'priv const ([A-Z]+): u8 = (\d+)\b')
if ($ops.Count -ne 10) { throw 'Check Studio action codes.' }
foreach ($op in $ops) {
    $id = $op.Groups[1].Value
    $code = $op.Groups[2].Value
    if (!$studio.Contains("const ${id}: u8 = $code;")) { throw "Inconsistent CLI step $id." }
}
$entry = (Get-Content -Raw -LiteralPath "$bloodSource/main.blood") -creplace '\s',''
$dispatch = (Get-Content -Raw -LiteralPath "$hostSource/desktop.rs") -creplace '\s',''
if (!$entry.Contains('fnrun(desktop:DesktopPlan,argc:u64,plan:EditorPlan,pairs:[EditorPair])->u8="ad_run"') -or
    !$dispatch.Contains('unsafeextern"C"fnad_run(desktop:&DesktopPlan,argc:u64,plan:&editor_args::EditorPlan,pairs:*consteditor_args::EditorPair,count:usize,)->u8')) {
    throw 'Check the ad_run calling convention and parameter order.'
}

$root = (Resolve-Path -LiteralPath $Release).ProviderPath
$copy = Join-Path $PSScriptRoot '../packaging/Copy-DesktopPair.ps1'
$tmp = Join-Path ([IO.Path]::GetTempPath()) ('assdrip-pair-' + [guid]::NewGuid().ToString('N'))
$files = @('assdrip.exe', 'ad_core.dll', 'ad_core.lib', 'ad_core.h')
$spec = 'desktop-artifacts.json'
$null = New-Item -ItemType Directory -Path $tmp
try {
    # Startup can fail before the build acquires its own lock. The caller's
    # resources and working directory must survive that path too.
    & {
        function blood { 'blood incompatible' }
        $guard = [IO.MemoryStream]::new()
        $cpu = $env:BLOOD_CPU
        $path = $env:PATH
        Push-Location $tmp
        try {
            $env:BLOOD_CPU = 'original'
            try {
                & "$PSScriptRoot/../packaging/Build-Desktop.ps1"
                throw 'An incompatible compiler was accepted.'
            } catch {
                if ($_.Exception.Message -notlike 'Expected Blood 0.0.23*') { throw }
            }
            if (!$guard.CanRead -or $PWD.Path -ne $tmp -or
                $env:BLOOD_CPU -cne 'original' -or $env:PATH -cne $path) {
                throw 'Failed desktop build changed caller state.'
            }
        } finally {
            $guard.Dispose()
            $env:BLOOD_CPU = $cpu
            Pop-Location
        }
    }
    $expected = Get-Content -Raw -LiteralPath "$root/$spec" | ConvertFrom-Json -AsHashtable
    foreach ($name in $files) {
        if ((Get-FileHash -LiteralPath "$root/$name").Hash -cne $expected[$name]) {
            throw "Unexpected source checksum for $name"
        }
    }
    foreach ($pair in 'Desktop', 'Kernel') {
        $source = Join-Path $tmp $pair
        $null = New-Item -ItemType Directory -Path $source
        & $copy -Release $root -Destination $source -Pair $pair
        if ($pair -eq 'Desktop') {
            # A matching pair built from an older checkout must not be
            # bundled under the dependency notices of a different build.
            foreach ($inputName in 'native/rust/Cargo.lock','native/rust/apps/assdrip/Cargo.toml',
                'apps/assdrip/ui/package-lock.json','apps/assdrip/ui/vendor/ui/package.json','core/package.lock') {
                $changed = $expected.Clone()
                $changed.dependencies = $expected.dependencies.Clone()
                $changed.dependencies[$inputName] = '0' * 64
                $changed | ConvertTo-Json | Set-Content -LiteralPath "$source/$spec"
                $rejected = $false
                try {
                    & $copy -Release $source -Destination $tmp -Pair Desktop
                } catch {
                    if (!$_.Exception.Message.StartsWith("The dependency input $inputName differs")) { throw }
                    $rejected = $true
                }
                if (!$rejected) { throw "Accepted an outdated dependency input $inputName." }
            }
            # A renamed input must be verified even when a valid default
            # executable is present in the same folder.
            Copy-Item -LiteralPath "$root/$spec" -Destination $source -Force
            [IO.File]::WriteAllBytes("$source/other.exe", [byte[]]@(1,2,3))
            $target = Join-Path $source 'alternate'
            $null = New-Item -ItemType Directory -Path $target
            $rejected = $false
            try {
                & "$PSScriptRoot/../packaging/Copy-DesktopFiles.ps1" -Executable "$source/other.exe" -Destination $target
            } catch {
                if (!$_.Exception.Message.StartsWith('The assdrip.exe file differs from the tested build.')) { throw }
                $rejected = $true
            }
            if (!$rejected) { throw 'The supplied executable was ignored.' }
        }
        $hashes = $expected.Clone()
        $companion = if ($pair -eq 'Desktop') { 'assdrip.exe' } else { 'ad_core.lib' }
        foreach ($name in 'ad_core.dll', $companion) {
            $target = Join-Path $source $name.Replace('.', '-')
            $null = New-Item -ItemType Directory -Path $target
            $hashes[$name] = '0' * 64
            $hashes | ConvertTo-Json | Set-Content -LiteralPath "$source/$spec"
            $rejected = $false
            try {
                & $copy -Release $source -Destination $target -Pair $pair
            } catch {
                if (!$_.Exception.Message.StartsWith("The $name file differs from the tested build.")) { throw }
                $rejected = $true
            }
            if (!$rejected) { throw "Accepted an inconsistent $pair input for $name" }
            $hashes[$name] = $expected[$name]
        }
    }
    # Keep every symbol and parameter unchanged, but give a private build
    # an incompatible revision. The executable must refuse it before the
    # importer receives any pointers, even outside the packaging scripts.
    $probeDir = Join-Path $tmp 'mismatch'
    $core = Join-Path $PSScriptRoot '../core'
    Copy-Item -LiteralPath $core -Destination $probeDir -Recurse -Filter '*.blood'
    $cpu = $env:BLOOD_CPU
    Push-Location $probeDir
    try {
        $env:BLOOD_CPU = 'generic'
        Copy-Item -LiteralPath "$core/package.lock", "$core/stop.c" -Destination $probeDir
        $code = [IO.File]::ReadAllText("$probeDir/abi.blood")
        $wrong = $code -creplace 'const KERNEL_ABI: u64 = 0x[0-9A-Fa-f_]+', 'const KERNEL_ABI: u64 = 0'
        if ($wrong -ceq $code) { throw 'Could not change the test revision.' }
        [IO.File]::WriteAllText("$probeDir/abi.blood", $wrong)
        & blood --slot mismatch build ad_core --release --emit cdylib --emit-header ad_core.h -o ad_core.dll | Out-Host
        if ($LASTEXITCODE) { throw 'Could not build the incompatible test kernel.' }
        if ((Get-FileHash ad_core.h).Hash -cne $expected['ad_core.h']) {
            throw 'The test must use the exact same exported declarations.'
        }
        Copy-Item -LiteralPath "$root/assdrip.exe" -Destination $probeDir
        $report = & ./assdrip.exe --inspect-mesh "$PSScriptRoot/fixtures/import/panel.glb" 2>&1 | Out-String
        if ($LASTEXITCODE -ne 1 -or $report -notmatch 'Incompatible ad_core\.dll') {
            throw "Incompatible DLL did not produce the expected refusal. $report"
        }
        Copy-Item -LiteralPath "$root/ad_core.dll" -Destination $probeDir -Force
        # A partial command must be rejected before opening a document.
        # These messages are part of the command-line contract.
        $missing = [ordered]@{
            '--import-captures' = 'AD_CAPTURE  Expected --import-captures project.uproject'
            '--inspect-mesh' = 'AD_PATH  Expected an imported garment or project'
            '--refine-motion' = 'AD_REFINE  Expected --refine-motion <saved project> <new directory>'
            '--adapt-weights' = 'AD_REFINE  Expected --adapt-weights <saved project> <new directory>'
            '--scan-motion' = 'AD_SCAN  Expected project.assdrip or manifest.json'
            '--read-result' = 'AD_PATH  Expected --read-result result.json'
            '--fit-sizes' = 'AD_SIZE  Expected --fit-sizes <project.assdrip> <new directory> <distance mm> <body name or profile hash>…'
            '--stage-test' = 'AD_EXPORT  Expected --stage-test project.assdrip copy.uproject GarmentName'
        }
        foreach ($flag in $missing.Keys) {
            $report = & ./assdrip.exe $flag 2>&1 | Out-String
            if ($LASTEXITCODE -ne 1 -or $report.TrimEnd() -cne $missing[$flag]) {
                throw "Incorrect usage diagnostic for $flag. $report"
            }
        }
        $report = & ./assdrip.exe --inspect-mesh "$PSScriptRoot/fixtures/import/panel.glb" | Out-String
        if ($LASTEXITCODE -or $report -notmatch '6 faces .* 2 parts') {
            throw 'Could not import a GLB with the matching DLL.'
        }
        # Exercise the full reverse call with both four-step and three-step
        # plans. Invalid destinations must precede project or engine access.
        $project = Join-Path $probeDir 'absent.uproject'
        $output = Join-Path $probeDir 'unsaved'
        $report = & ./assdrip.exe --import-project absent-engine $project $probeDir 2>&1 | Out-String
        if ($LASTEXITCODE -ne 1 -or $report -notmatch 'Choose a new wardrobe folder\.') {
            throw "Import preflight failed. $report"
        }
        $report = & ./assdrip.exe --connect-wardrobe absent-engine absent-file $project $output 2>&1 | Out-String
        if ($LASTEXITCODE -ne 1 -or $report -notmatch 'Choose an unused directory outside the shared collection\.' -or (Test-Path -LiteralPath $output)) {
            throw "Reconnect preflight failed. $report"
        }
    } finally {
        Pop-Location
        $env:BLOOD_CPU = $cpu
        foreach ($name in $files + 'package.lock' + 'stop.c') {
            [IO.File]::Delete((Join-Path $probeDir $name))
        }
        Get-ChildItem -LiteralPath $probeDir -Recurse -File -Filter '*.blood' |
            ForEach-Object { [IO.File]::Delete($_.FullName) }
        Get-ChildItem -LiteralPath $probeDir -Recurse -Directory | Sort-Object FullName -Descending |
            ForEach-Object { [IO.Directory]::Delete($_.FullName) }
        [IO.Directory]::Delete($probeDir)
    }
    'Verified both desktop pairs and rejected four stale artifacts, five stale dependency inputs, an unrelated executable and an incompatible kernel at startup.'
} finally {
    # Only the fixed artifacts created in this test's fresh directory.
    foreach ($pair in 'Desktop', 'Kernel') {
        $source = Join-Path $tmp $pair
        if (![IO.Directory]::Exists($source)) { continue }
        foreach ($folder in 'ad_core-dll', 'assdrip-exe', 'ad_core-lib', 'alternate') {
            $target = Join-Path $source $folder
            if (![IO.Directory]::Exists($target)) { continue }
            foreach ($name in $files) { [IO.File]::Delete("$target/$name") }
            [IO.Directory]::Delete($target)
        }
        foreach ($name in $files + $spec + 'other.exe') { [IO.File]::Delete("$source/$name") }
        [IO.Directory]::Delete($source)
    }
    [IO.Directory]::Delete($tmp)
}
