#Requires -Version 7.2
# Launch only the supplied executable. Use a fresh library and WebView2 data directory.
[CmdletBinding()]
param(
    [string]$Executable = "$PSScriptRoot/../target/x86_64-pc-windows-msvc/release/assdrip.exe",
    [switch]$Controls,
    # Opt in for a trusted multi-frame motion. No global keyboard or mouse input.
    [switch]$Playback,
    # Optional dedicated directory of a trusted disposable wardrobe with a fitted garment.
    [string]$Wardrobe
)
$ErrorActionPreference = 'Stop'
function Get-StudioControlSummary([Diagnostics.Process]$Studio, [bool]$Loaded, [bool]$HasClip) {
    $timer = [Diagnostics.Stopwatch]::StartNew()
    $previous = $null
    while ($timer.Elapsed.TotalSeconds -lt 35) {
        Start-Sleep -Milliseconds 250
        $Studio.Refresh()
        if ($Studio.HasExited) { throw "Studio exited before rendering the controls." }
        $window = [System.Windows.Automation.AutomationElement]::FromHandle($Studio.MainWindowHandle)
        if ($window.Current.ProcessId -ne $Studio.Id) { throw 'Unexpected Studio window owner.' }
        $elements = $window.FindAll(
            [System.Windows.Automation.TreeScope]::Descendants,
            [System.Windows.Automation.Condition]::TrueCondition
        )
        $controls = @(foreach ($child in $elements) {
            $entry = $child.Current
            [pscustomobject]@{
                kind = $entry.ControlType.ProgrammaticName
                name = $entry.Name
                enabled = $entry.IsEnabled
                access = $entry.AccessKey
                accelerator = $entry.AcceleratorKey
            }
        })
        $buttons = @($controls | Where-Object kind -eq 'ControlType.Button')
        $marker = if ($Loaded) { 'Motion library' } else { 'Drop OBJ, FBX, glTF or GLB here' }
        $fabric = $buttons.name -ccontains 'Fabric preview' -or $buttons.name -ccontains 'Set up fabric movement'
        $play = @($buttons | Where-Object { $_.name -ceq 'Play' })
        $ready = !$Loaded -or ($play.Count -eq 1 -and $play[0].enabled -eq $HasClip -and $fabric -eq $HasClip)
        if (!$ready -or $buttons.name -cnotcontains $marker -or $buttons.name -cnotcontains 'Save wardrobe (Ctrl+S)') {
            $previous = $null
            continue
        }
        # Control names can contain local paths. Never put them into a test log.
        $json = ConvertTo-Json -InputObject $controls -Compress
        $digest = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($json)))
        if ($digest -ceq $previous) {
            return [pscustomobject]@{ nodes = $controls.Count; buttons = $buttons.Count; sha256 = $digest }
        }
        $previous = $digest
    }
    throw "No stable Studio controls appeared."
}

function Test-StudioTimeline([Diagnostics.Process]$Studio) {
    # Limit every operation to the new application's window and the named
    # timeline buttons. Never activate a dialog or move the system cursor.
    $buttons = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::ControlTypeProperty,
        [System.Windows.Automation.ControlType]::Button
    )
    function Wait-StudioButton([string]$Pattern) {
        $wait = [Diagnostics.Stopwatch]::StartNew()
        do {
            $Studio.Refresh()
            if ($Studio.HasExited) { throw 'Studio exited during playback.' }
            $window = [System.Windows.Automation.AutomationElement]::FromHandle($Studio.MainWindowHandle)
            if ($window.Current.ProcessId -ne $Studio.Id) { throw 'Unexpected playback window owner.' }
            # The playback panel opens after the first seek and duplicates
            # the transport labels. Identify the footer by its button order.
            $all = $window.FindAll([System.Windows.Automation.TreeScope]::Descendants, $buttons)
            $found = @(for ($i = 0; $i + 4 -lt $all.Count; $i++) {
                if ($all[$i].Current.Name -cne 'Reference pose' -or
                    $all[$i+1].Current.Name -cne 'Previous frame' -or
                    $all[$i+2].Current.Name -cnotmatch '^(Play|Pause)$' -or
                    $all[$i+3].Current.Name -cne 'Next frame' -or
                    $all[$i+4].Current.Name -cne 'Loop') { continue }
                for ($j = $i; $j -lt $all.Count; $j++) {
                    $item = $all[$j].Current
                    if ($item.IsEnabled -and $item.Name -cmatch $Pattern) { $all[$j] }
                    if ($item.Name -clike 'Go to frame*') { break }
                }
            })
            if ($found.Count -eq 1) { return $found[0] }
            Start-Sleep -Milliseconds 80
        } while ($wait.Elapsed.TotalSeconds -lt 12)
        $status = @($window.FindAll([System.Windows.Automation.TreeScope]::Descendants, $buttons) |
            ForEach-Object { $_.Current } |
            Where-Object { $_.Name -cmatch '^(Play|Pause|Next frame|Previous frame|Reference pose|Go to frame from reference pose|Go to frame, current frame [0-9]+ of [0-9]+)$' } |
            ForEach-Object { "$($_.Name) enabled=$($_.IsEnabled)" })
        throw "Timeline did not reach $Pattern. $($status -join ', ')"
    }
    function Invoke-StudioButton([string]$Name) {
        $button = Wait-StudioButton ('^' + [regex]::Escape($Name) + '$')
        $action = $null
        $invoke = $button.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref]$action)
        if (!$invoke -and !$button.TryGetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern, [ref]$action)) {
            $available = $button.GetSupportedPatterns().ProgrammaticName -join ', '
            throw "Cannot activate $Name with supported patterns ($available)."
        }
        if ($button.Current.Name -cne $Name) { throw 'The playback control changed.' }
        if ($invoke) { $action.Invoke() } else { $action.Toggle() }
    }
    $null = Wait-StudioButton '^Go to frame from reference pose$'
    Invoke-StudioButton 'Next frame'
    $null = Wait-StudioButton '^Go to frame, current frame 1 of [1-9][0-9]*$'
    Invoke-StudioButton 'Previous frame'
    $null = Wait-StudioButton '^Go to frame, current frame 0 of [1-9][0-9]*$'
    Invoke-StudioButton 'Play'
    $null = Wait-StudioButton '^Go to frame, current frame [1-9][0-9]* of [1-9][0-9]*$'
    Invoke-StudioButton 'Pause'
    $null = Wait-StudioButton '^Play$'
    Invoke-StudioButton 'Reference pose'
    $null = Wait-StudioButton '^Go to frame from reference pose$'
}

if ($Playback -and (!$Wardrobe -or !$Controls)) { throw 'Playback requires -Wardrobe and -Controls.' }
if ($Controls) { Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes }
if ($Wardrobe) {
    $source = Get-Item -LiteralPath $Wardrobe -Force
    if (!$source.PSIsContainer -or $source.LinkType -or
        !(Test-Path -LiteralPath "$source/wardrobe.adwardrobe" -PathType Leaf) -or
        (Get-ChildItem -LiteralPath $source.FullName -Recurse -Force -Attributes ReparsePoint)) {
        throw 'Expected a separate wardrobe directory without links.'
    }
    foreach ($item in Get-ChildItem -LiteralPath $source.FullName -Force) {
        if ($item.Name -cnotmatch '^(?:wardrobe\.adwardrobe|\.assdrip\.lock|[a-f0-9]{32})$') {
            throw 'Unexpected file in test wardrobe directory.'
        }
    }
}
$start = [Diagnostics.ProcessStartInfo]::new((Resolve-Path -LiteralPath $Executable).Path)
$dir = Join-Path ([IO.Path]::GetTempPath()) ('assdrip-studio-' + [guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory -Path $dir
try {
    $hasClip = $false
    if ($Wardrobe) {
        $copy = Join-Path $dir 'Wardrobe'
        Copy-Item -LiteralPath $source.FullName -Destination $copy -Recurse -Force
        $manifest = Join-Path $copy 'wardrobe.adwardrobe'
        if ($Controls) {
            $saved = Get-Content -LiteralPath $manifest -Raw | ConvertFrom-Json -AsHashtable
            if (!$saved.pieces.Count) { throw 'Expected a fitted garment in this test wardrobe.' }
            $hasClip = $null -ne $saved['motion']
            if ($Playback -and !$hasClip) { throw 'Playback needs a saved motion clip.' }
        }
        $start.ArgumentList.Add($manifest)
    }
    if ($Controls) { $start.Environment['WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS'] = '--force-renderer-accessibility' }
    $start.WorkingDirectory = $dir
    $start.Environment['ASSDRIP_HOME'] = Join-Path $dir 'library'
    $start.Environment['WEBVIEW2_USER_DATA_FOLDER'] = Join-Path $dir 'webview'
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.WindowStyle = 'Hidden'
    $timer = [Diagnostics.Stopwatch]::StartNew()
    $process = [Diagnostics.Process]::Start($start)
    try {
        while ($true) {
            $process.Refresh()
            if ($process.HasExited) { throw "Early exit $($process.ExitCode)" }
            if ($process.MainWindowHandle -ne 0 -and $process.MainWindowTitle -eq 'AssDrip') { break }
            if ($timer.Elapsed.TotalSeconds -gt 40) { throw 'Timed out waiting for the Studio window.' }
            Start-Sleep -Milliseconds 5
        }
        $opened = $timer.Elapsed.TotalMilliseconds
        do {
            $children = @(Get-CimInstance Win32_Process -Filter "ParentProcessId=$($process.Id) AND Name='msedgewebview2.exe'")
            if ($children.Count) { break }
            Start-Sleep -Milliseconds 200
        } while (!$process.HasExited -and $timer.Elapsed.TotalSeconds -lt 45)
        if (!$children.Count) { throw 'WebView2 did not start.' }
        $runtime = Get-Process -Id $children.ProcessId -ErrorAction Stop
        Start-Sleep -Seconds 2
        $process.Refresh()
        if (!$process.Responding -or $process.HasExited) { throw 'Studio is unresponsive.' }
        if ($Controls) { $tree = Get-StudioControlSummary $process ([bool]$Wardrobe) $hasClip }
        if ($Playback) { Test-StudioTimeline $process }
        if (!$process.CloseMainWindow() -or !$process.WaitForExit(15000)) { throw 'Studio did not close normally.' }
        if ($process.ExitCode) { throw "Studio failed with exit code $($process.ExitCode)" }
        foreach ($child in $runtime) {
            if (!$child.WaitForExit(15000)) { throw 'WebView2 still owns its temporary profile.' }
            $child.Dispose()
        }
        $result = [ordered]@{window_ms=$opened; webview_processes=$children.Count; exit=$process.ExitCode}
        if ($Controls) { $result.controls = $tree }
        [pscustomobject]$result
    } finally {
        # Never look up or close another process by its name.
        if (!$process.HasExited) { $process.Kill($true); $process.WaitForExit() }
        $process.Dispose()
    }
} finally {
    if ((Resolve-Path -LiteralPath $dir).Path -ne $dir -or
        (Get-Item -LiteralPath $dir -Force).LinkType -or
        (Split-Path -Parent $dir) -ne [IO.Path]::TrimEndingDirectorySeparator([IO.Path]::GetTempPath()) -or
        (Split-Path -Leaf $dir) -notmatch '^assdrip-studio-[0-9a-f]{32}$') { throw 'Unexpected Studio directory.' }
    for ($attempt = 0; ; $attempt++) {
        try {
            Remove-Item -LiteralPath $dir -Recurse -Force
            break
        } catch [IO.IOException] {
            if ($attempt -ge 20) { throw }
            Start-Sleep -Milliseconds 250
        }
    }
}
