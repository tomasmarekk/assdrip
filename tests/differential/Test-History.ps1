#Requires -Version 7.2
<#
.SYNOPSIS
Compare editor history and time isolated edits without starting the desktop.
.DESCRIPTION
Supply a trusted original Rust checkout and an existing Windows x64 release.
Both histories use the same Layout and solved mesh identities. Timings
cover history transitions and exclude decoding, rendering and mesh processing. The default candidate paths follow Build-Desktop.ps1.
.EXAMPLE
./tests/differential/Test-History.ps1 -ReferenceSource ../reference -CandidateTarget ./target -CoreDir ./target/link
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)] [ValidateNotNullOrEmpty()] [string]$ReferenceSource,
    [string]$CandidateTarget = (Join-Path $PSScriptRoot '../../target'),
    [string]$CoreDir = (Join-Path $PSScriptRoot '../../target/link')
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$rust = (Resolve-Path -LiteralPath "$PSScriptRoot/../../native/rust").ProviderPath
$reference = (Resolve-Path -LiteralPath "$ReferenceSource/crates/ad-project/src/edit.rs").ProviderPath
$target = (Resolve-Path -LiteralPath $CandidateTarget).ProviderPath
$triple = 'x86_64-pc-windows-msvc'
$release = "$target/$triple/release"
$deps = "$release/deps"
$libs = "$release/stream-libs.json"
$index = if (Test-Path -LiteralPath $libs) { Get-Content -Raw -LiteralPath $libs | ConvertFrom-Json -AsHashtable }
function Get-Dependency([string]$Name) {
    if ($index) { return "$Name=$deps/$($index[$Name])" }
    $files = @(Get-ChildItem -LiteralPath $deps -File -Filter "lib$Name-*.rlib")
    if ($files.Count -ne 1) { throw "Expected one release $Name library or a Build-Desktop.ps1 dependency index." }
    "$Name=$($files[0].FullName)"
}

# Reuse just the original two-stack implementation with the candidate layout.
$source = [IO.File]::ReadAllText($reference)
$start = $source.IndexOf('pub struct History {', [StringComparison]::Ordinal)
$end = $source.IndexOf('#[cfg(test)]', [Math]::Max(0, $start), [StringComparison]::Ordinal)
if ($start -lt 0 -or $end -lt 0 -or !$source.Contains('undo: Vec<Layout>')) {
    throw 'Expected an independent reference with the original history stacks.'
}
$base = [IO.Path]::GetFullPath([IO.Path]::GetTempPath())
$id = 'assdrip-history-' + [guid]::NewGuid().ToString('N')
$temp = (New-Item -ItemType Directory -Path (Join-Path $base $id)).FullName
$previous = $env:AD_HISTORY_REFERENCE
$oldLayout = $env:AD_HISTORY_LAYOUT
$oldInput = $env:AD_HISTORY_INPUT
try {
    $env:AD_HISTORY_LAYOUT = $reference
    $env:AD_HISTORY_REFERENCE = "$temp/original.rs"
    [IO.File]::WriteAllText($env:AD_HISTORY_REFERENCE, $source.Substring($start, $end - $start))
    # Exercise the original Studio branches against their own layout and
    # history types. Replace only the UI borrows, dirty flag and error wrapper.
    $studio = [IO.File]::ReadAllText((Resolve-Path "$ReferenceSource/apps/assdrip/src/studio/mod.rs").Path)
    $spacing = [IO.File]::ReadAllText((Resolve-Path "$ReferenceSource/apps/assdrip/src/studio/layering.rs").Path)
    function Get-HistoryBranch([string]$Code, [string]$Start, [string]$End) {
        $at = $Code.IndexOf($Start, [StringComparison]::Ordinal)
        $until = $Code.IndexOf($End, [Math]::Max(0, $at), [StringComparison]::Ordinal)
        if ($at -lt 0 -or $until -lt 0) { throw "Missing reference branch $Start" }
        $Code.Substring($at, $until - $at).Replace('piece.visible', 'visible').Replace('w.dirty', 'dirty')
    }
    $fabric = Get-HistoryBranch $studio 'if !piece.visible || h.revision.0 != revision || h.preview() || !settings.valid()' '            Gravity {'
    $numbers = Get-HistoryBranch $studio 'if !piece.visible' '            SetLayering {'
    $start = $numbers.LastIndexOf('if !visible', [StringComparison]::Ordinal)
    if ($start -lt 0 -or !$numbers.Substring($start).Contains('if gravity')) { throw 'Missing tuning reference' }
    $numbers = $numbers.Substring($start)
    $layer = Get-HistoryBranch $spacing 'if !piece.visible' '    Ok(())'
    $layer = $layer.Replace('let history = &mut piece.scene.edit.as_mut().unwrap().history;', '')
    $env:AD_HISTORY_INPUT = $temp
    # Reuse the original separate-body policy on the same Layout as
    # the reference stacks. Leave the field selection and revision intact.
    $library = [IO.File]::ReadAllText((Resolve-Path "$ReferenceSource/apps/assdrip/src/library.rs").Path)
    $separate = Get-HistoryBranch $library 'let mut layout = garment.history.current.clone();' 'garment.save = project::SaveState'
    $separate = $separate.Replace('garment.history', 'history').Replace('ad_project::edit::History', 'reference::History')
    [IO.File]::WriteAllText("$temp/separate.rs", "{$separate history}")
    [IO.File]::WriteAllText("$temp/fabric.rs", "{$fabric")
    [IO.File]::WriteAllText("$temp/numbers.rs", "{$numbers")
    [IO.File]::WriteAllText("$temp/layer.rs", "{$layer}")
    Copy-Item -LiteralPath "$CoreDir/ad_core.dll", "$CoreDir/ad_core.lib" -Destination $temp
    Write-Output "ad_core.dll SHA256=$((Get-FileHash -LiteralPath "$temp/ad_core.dll").Hash)"
    # Observe the actual bootstrap in this temporary domain crate. Require
    # exactly one successful history call across all subsequent transactions.
    Copy-Item -LiteralPath "$rust/crates/ad-domain/src" -Destination "$temp/domain" -Recurse
    $path = "$temp/domain/kernel/history.rs"
    $adapter = [IO.File]::ReadAllText($path)
    $call = 'let valid = ad_history(&mut rules.slots, &mut rules.policy)'
    if (!$adapter.Contains($call)) { throw 'Check the history bootstrap guard.' }
    # Reject an undersized output and single unwritten bytes. A well-formed
    # record can still refer to a range outside the undo prefix.
    $probe = @'
            println!("AD_HISTORY_BOOTSTRAP");
            let capacity = rules.slots.len() - usize::from(std::env::args().nth(1).as_deref() == Some("short"));
            let unset = rules.slots[100].first;
            let response = ad_history(&mut rules.slots[..capacity], &mut rules.policy);
            match std::env::args().nth(1).as_deref() {
                Some("missing-view") => rules.policy.views[31] = unset,
                Some("missing-draft") => rules.policy.impacts[5].restore = unset,
                Some("publish-preview") => rules.policy.impacts[6].restore = 0,
                Some("lost-refit") => rules.policy.impacts[4].restore = 1,
                Some("disabled-begin") => rules.policy.navigation[0] &= !1,
                Some("missing-impact") => rules.policy.impacts[5].pose = unset,
                Some("stale-solution") => rules.policy.impacts[6].solution = 0,
                Some("missing-mask") => rules.policy.impacts[6].mask = unset,
                Some("missing-movement") => rules.policy.impacts[6].movement = unset,
                Some("incomplete") => rules.slots[100].first = unset,
                Some("missing-action") => rules.policy.changes[7] = unset,
                Some("invalid-probe") => rules.policy.probes[2] |= 4,
                Some("invalid-discard") => rules.policy.changes[6] = rules.policy.changes[3],
                Some("lost-discard-revision") => rules.policy.changes[6] = rules.policy.changes[0],
                Some("lost-restore-frame") => rules.policy.changes[3] = rules.policy.changes[0],
                Some("invalid-append") => rules.policy.changes[2] = rules.policy.changes[6],
                Some("invalid-start") => rules.slots[2].first = 3,
                Some("invalid-cursor") => rules.slots[0].step[1].cursor = 2,
                Some("invalid-step") => rules.slots[50].step[0].destination -= 1,
                Some("invalid-replay") => rules.policy.probes[6] |= 8,
                Some("missing-permission") => rules.policy.probes[15] = unset,
                Some("lost-parent-dirty") => rules.policy.changes[14] &= !4,
                Some("lost-undo") => rules.policy.navigation[6] &= !2,
                Some("blocked-redo") => rules.policy.navigation[5] |= 4,
                Some("lost-skin-probe") => rules.policy.probes[6] &= !4,
                Some("invalid-window") => {
                    // Even dropping a single entry is impossible for an empty prefix.
                    rules.slots[0].first = 1;
                }
                _ => {}
            }
            let valid = response
'@
    [IO.File]::WriteAllText($path, $adapter.Replace($call, $probe))
    $common = @(
        '+1.97.0', '--edition=2024', '--target', $triple, '-O',
        '-L', "dependency=$deps", '-L', "dependency=$target/release/deps",
        '-L', "native=$temp", '--extern', (Get-Dependency 'glam')
    )
    $domain = "$temp/libad_domain.rlib"
    & rustc @common --crate-type rlib --crate-name ad_domain "$temp/domain/lib.rs" -o $domain
    if ($LASTEXITCODE) { throw 'Failed to compile the domain adapter.' }
    $serde = Get-Dependency 'serde'
    foreach ($overflow in 'yes', 'no') {
        $exe = "$temp/history-$overflow.exe"
        & rustc @common --extern "ad_domain=$domain" --extern $serde -C "overflow-checks=$overflow" `
            "$rust/differential/history.rs" -o $exe
        if ($LASTEXITCODE) { throw 'Failed to build the history comparison.' }
        if ($overflow -eq 'yes') {
            foreach ($case in 'short', 'incomplete', 'missing-draft', 'publish-preview', 'lost-refit', 'disabled-begin', 'missing-impact', 'stale-solution', 'missing-mask', 'missing-movement', 'missing-view', 'invalid-window', 'invalid-cursor', 'missing-action', 'invalid-discard', 'invalid-probe', 'invalid-append', 'invalid-start', 'invalid-step', 'invalid-replay', 'missing-permission', 'lost-discard-revision', 'lost-restore-frame', 'lost-parent-dirty', 'lost-undo', 'blocked-redo', 'lost-skin-probe') {
                $result = @(& $exe $case 2>&1)
                if ($LASTEXITCODE -or @($result -eq 'AD_HISTORY_BOOTSTRAP').Count -ne 1) {
                    throw "Failed to reject $case history bootstrap. $result"
                }
                $result
            }
        }
        $result = @(& $exe $overflow 2>&1)
        if ($LASTEXITCODE -or @($result -eq 'AD_HISTORY_BOOTSTRAP').Count -ne 1) {
            throw "History comparison failed with overflow checks $overflow. $result"
        }
        $result
    }
} finally {
    $env:AD_HISTORY_REFERENCE = $previous
    $env:AD_HISTORY_LAYOUT = $oldLayout
    $env:AD_HISTORY_INPUT = $oldInput
    if ($temp -eq (Join-Path $base $id)) { Remove-Item -LiteralPath $temp -Recurse -Force }
}
