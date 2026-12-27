#Requires -Version 7.2
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Executable,
    [Parameter(Mandatory)][string]$Resource
)
$ErrorActionPreference = 'Stop'
if (!$IsWindows -or ![IO.Path]::IsPathFullyQualified($Executable) -or ![IO.Path]::IsPathFullyQualified($Resource)) {
    throw 'Expected absolute Windows paths to the linked executable and Tauri resource file.'
}
$exe = Get-Item -LiteralPath $Executable
$res = Get-Item -LiteralPath $Resource
if ($exe.Extension -ne '.exe' -or $exe.LinkType -or $res.Length -lt 128 -or $res.Length -gt 8MB) {
    throw 'Unexpected desktop executable or resource file.'
}

# Read only the ordinal Win32 resources emitted by tauri-winres. Its resource.lib
# is an MSVC RES file. Passing it to the linker duplicates Blood's version and manifest.
$bytes = [IO.File]::ReadAllBytes($res.FullName)
$resources = @{}
for ($p = 0; $p -lt $bytes.Length; $p += 32 + (($size + 3) -band -4)) {
    if ($bytes.Length - $p -lt 32 -or [BitConverter]::ToUInt32($bytes, $p + 4) -ne 32 -or
        [BitConverter]::ToUInt16($bytes, $p + 8) -ne 65535 -or [BitConverter]::ToUInt16($bytes, $p + 12) -ne 65535) {
        throw 'Expected ordinal resource headers.'
    }
    $size = [BitConverter]::ToUInt32($bytes, $p)
    $type = [BitConverter]::ToUInt16($bytes, $p + 10)
    $id = [BitConverter]::ToUInt16($bytes, $p + 14)
    if (!$p -and !$size -and !$type -and !$id) { continue }
    if (!$size -or $size -gt ($bytes.Length - $p - 32) -or [BitConverter]::ToUInt16($bytes, $p + 22) -ne 1033 -or
        !(($type -eq 3 -and $id -gt 0) -or ($type -eq 14 -and $id -eq 32512) -or ($type -in 16,24 -and $id -eq 1))) {
        throw 'Unexpected Tauri desktop resource.'
    }
    $data = [byte[]]::new($size)
    [Buffer]::BlockCopy($bytes, $p + 32, $data, 0, $size)
    $resources.Add("$type-$id", $data)
}
if ($p -ne $bytes.Length) { throw 'Truncated resource alignment.' }
foreach ($key in '3-1', '14-32512', '16-1', '24-1') {
    if (!$resources.ContainsKey($key)) { throw "Missing desktop resource $key." }
}

$sdk = Get-ItemPropertyValue 'HKLM:\SOFTWARE\Microsoft\Windows Kits\Installed Roots' KitsRoot10
$mt = Get-ChildItem "$sdk/bin/*/x64/mt.exe" -File |
    Sort-Object { [version]$_.Directory.Parent.Name } -Descending | Select-Object -First 1
if (!$mt) { throw 'Install Windows SDK with the x64 Manifest Tool.' }
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class AssDripResources {
    [DllImport("kernel32", SetLastError=true, CharSet=CharSet.Unicode)]
    public static extern IntPtr BeginUpdateResource(string file, bool deleteExisting);
    [DllImport("kernel32", SetLastError=true, CharSet=CharSet.Unicode)]
    public static extern bool UpdateResource(IntPtr update, IntPtr type, IntPtr id, ushort language, byte[] payload, uint size);
    [DllImport("kernel32", SetLastError=true, CharSet=CharSet.Unicode)]
    public static extern bool EndUpdateResource(IntPtr update, bool discard);
}
'@

# Work on an unsigned copy and replace the linked image only after all checks.
$temp = Join-Path $exe.DirectoryName ([Guid]::NewGuid().ToString('N'))
$stage = "$temp.exe"
$tauri = "$temp.tauri.manifest"
$merged = "$temp.merged.manifest"
$image = [IO.File]::OpenRead($exe.FullName)
try {
    $reader = [Reflection.PortableExecutable.PEReader]::new($image, [Reflection.PortableExecutable.PEStreamOptions]::LeaveOpen)
    try { $cert = $reader.PEHeaders.PEHeader.CertificateTableDirectory } finally { $reader.Dispose() }
    if ($cert.Size -or $cert.RelativeVirtualAddress -or (Get-AuthenticodeSignature -LiteralPath $exe.FullName).Status -ne 'NotSigned') {
        throw 'Desktop resources must be applied before signing.'
    }
    [IO.File]::Copy($exe.FullName, $stage)
    [IO.File]::WriteAllBytes($tauri, $resources['24-1'])
    & $mt.FullName -nologo "-inputresource:$stage;#1" -manifest $tauri "-out:$merged" | Out-Null
    if ($LASTEXITCODE) { throw 'Could not merge the Blood and Tauri application manifests.' }
    [xml]$manifest = Get-Content -LiteralPath $merged -Raw -Encoding utf8
    $controls = "//*[local-name()='assemblyIdentity' and @name='Microsoft.Windows.Common-Controls' and @version='6.0.0.0']"
    $dpi = "//*[local-name()='dpiAwareness' and text()='PerMonitorV2']"
    $level = "//*[local-name()='requestedExecutionLevel' and @level='asInvoker' and @uiAccess='false']"
    if (!$manifest.SelectSingleNode($controls) -or !$manifest.SelectSingleNode($dpi) -or !$manifest.SelectSingleNode($level)) {
        throw 'Missing Common Controls, DPI awareness or user-level execution in the desktop manifest.'
    }
    $resources['24-1'] = [IO.File]::ReadAllBytes($merged)
    $update = [AssDripResources]::BeginUpdateResource($stage, $false)
    if ($update -eq [IntPtr]::Zero) { throw [ComponentModel.Win32Exception]::new() }
    $discard = $true
    try {
        foreach ($key in $resources.Keys) {
            $type, $id = $key.Split('-')
            $data = $resources[$key]
            if (![AssDripResources]::UpdateResource($update, [int]$type, [int]$id, 1033, $data, $data.Length)) {
                throw [ComponentModel.Win32Exception]::new()
            }
        }
        $discard = $false
    } finally {
        if (![AssDripResources]::EndUpdateResource($update, $discard)) { throw [ComponentModel.Win32Exception]::new() }
    }
    $version = [Diagnostics.FileVersionInfo]::GetVersionInfo($stage)
    if ($version.ProductName -ne 'AssDrip' -or !$version.FileVersion) { throw 'Invalid desktop version information.' }
    $image.Dispose()
    [IO.File]::Move($stage, $exe.FullName, $true)
} finally {
    $image.Dispose()
    foreach ($path in $tauri, $merged, $stage) { [IO.File]::Delete($path) }
}
