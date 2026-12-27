#Requires -Version 7.2
<#
.SYNOPSIS
Compare complete CLI outputs and editor PNGs on an inactive Windows desktop.
.DESCRIPTION
Use two trusted Windows x64 builds in the current user's interactive session.
The script never switches the input desktop or changes the pointer position.
The PNG comparison includes the entire frame, even panel hover highlights.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)] [string]$Reference,
    [Parameter(Mandatory)] [string]$Candidate,
    [string]$Fixtures = (Join-Path $PSScriptRoot 'fixtures')
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
if (!$IsWindows -or [IntPtr]::Size -ne 8) { throw 'Expected Windows x64.' }
$referencePath = (Resolve-Path -LiteralPath $Reference).ProviderPath
$candidatePath = (Resolve-Path -LiteralPath $Candidate).ProviderPath
if ($referencePath -eq $candidatePath) { throw 'Supply two separate executable paths.' }
$fixturePath = (Resolve-Path -LiteralPath $Fixtures).ProviderPath

# A cursor crossing the editor during capture changes the egui panel border.
# STARTUPINFO.lpDesktop lets both builds inherit the same inactive desktop.
if (!('AssDripSnapshotDesktop' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.ComponentModel;
using System.Runtime.InteropServices;
using System.Text;
public static class AssDripSnapshotDesktop {
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    struct Startup {
        internal uint size;
        internal IntPtr reserved;
        internal string desktop;
        internal IntPtr title;
        internal uint x, y, width, height, cols, rows, fill, flags;
        internal ushort show, length;
        internal IntPtr bytes, input, output, error;
    }
    [StructLayout(LayoutKind.Sequential)]
    struct Child {
        internal IntPtr process, thread;
        internal uint pid, tid;
    }
    [DllImport("user32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern IntPtr CreateDesktop(string name, IntPtr device, IntPtr mode,
        uint flags, uint access, IntPtr security);
    [DllImport("user32.dll", SetLastError = true)]
    static extern bool CloseDesktop(IntPtr desktop);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern bool CreateProcess(string app, StringBuilder cmd, IntPtr pa, IntPtr ta,
        bool inherit, uint flags, IntPtr env, IntPtr cwd, ref Startup info, out Child child);
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern uint WaitForSingleObject(IntPtr handle, uint timeout);
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool GetExitCodeProcess(IntPtr process, out uint code);
    [DllImport("kernel32.dll")]
    static extern bool CloseHandle(IntPtr handle);

    public static uint Run(string pwsh, string script) {
        var info = new Startup { size = (uint)Marshal.SizeOf<Startup>(),
            desktop = "AssDripSnapshots" + Guid.NewGuid().ToString("N") };
        // READOBJECTS | CREATEWINDOW | WRITEOBJECTS. No switch or hook access.
        IntPtr zero = IntPtr.Zero;
        var desk = CreateDesktop(info.desktop, zero, zero, 0, 0x83, zero);
        if (desk == zero) throw new Win32Exception();
        try {
            string encoded = Convert.ToBase64String(Encoding.Unicode.GetBytes(script));
            var cmd = new StringBuilder("\"" + pwsh + "\" -NoLogo -NoProfile -NonInteractive -EncodedCommand " + encoded);
            Child child;
            if (!CreateProcess(pwsh, cmd, zero, zero, false, 0x08000000, zero, zero, ref info, out child))
                throw new Win32Exception();
            try {
                // Measure-Desktop enforces a timeout for each executable.
                if (WaitForSingleObject(child.process, uint.MaxValue) != 0)
                    throw new Win32Exception();
                uint code;
                if (!GetExitCodeProcess(child.process, out code)) throw new Win32Exception();
                return code;
            } finally {
                CloseHandle(child.thread);
                CloseHandle(child.process);
            }
        } finally {
            CloseDesktop(desk);
        }
    }
}
'@
}

$file = [IO.Path]::GetTempFileName()
try {
    # Serialize paths as data. They are never evaluated as PowerShell source.
    $settings = @{
        Reference = $referencePath
        Candidate = $candidatePath
        Fixtures = $fixturePath
        Runner = Join-Path $PSScriptRoot 'Measure-Desktop.ps1'
        Report = $file
    } | ConvertTo-Json -Compress
    $encoded = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($settings))
    $script = @'
$ErrorActionPreference = 'Stop'
$job = [Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('PARAMETERS')) | ConvertFrom-Json
try {
    $rows = @(& $job.Runner -Reference $job.Reference -Candidate $job.Candidate -Fixtures $job.Fixtures -Rounds 1 -Snapshot)
    if ($rows.Count -ne 36) { throw "Expected 36 measured records, got $($rows.Count)." }
    $rows | ConvertTo-Json | Set-Content -LiteralPath $job.Report
} catch {
    $_ | Out-String | Set-Content -LiteralPath $job.Report
    exit 1
}
'@
    $code = [AssDripSnapshotDesktop]::Run((Join-Path $PSHOME 'pwsh.exe'), $script.Replace('PARAMETERS', $encoded))
    $report = Get-Content -Raw -LiteralPath $file
    if ($code -ne 0) { throw "Snapshot comparison exited $code. $report" }
    $rows = @($report | ConvertFrom-Json)
    if ($rows.Count -ne 36) { throw 'Incomplete snapshot comparison.' }
    "Matched $($rows.Count) CLI records, including three editor PNGs and the empty-view rejection."
} finally {
    [IO.File]::Delete($file)
}
