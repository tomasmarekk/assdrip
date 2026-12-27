#Requires -Version 7.2
# Binary payloads can contain both compiler paths and escaped text.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][AllowEmptyCollection()][byte[]]$Payload,
    [Parameter(Mandatory)][string]$Directory
)
$ErrorActionPreference = 'Stop'
$paths = @($Directory, $Directory.Replace('\','/'), $Directory.Replace('\','\\'))
$ignoreCase = [StringComparison]::OrdinalIgnoreCase

# Latin1 gives a lossless byte view. ASCII paths can be found directly
# in UTF-8, and a wide path can begin at either byte alignment.
$view = [Text.Encoding]::Latin1.GetString($Payload)
foreach ($path in $paths) {
    $wide = [Text.Encoding]::Latin1.GetString([Text.Encoding]::Unicode.GetBytes($path))
    if ($view.Contains($path, $ignoreCase) -or $view.Contains($wide, $ignoreCase)) { return $true }
}
if ($Directory -cmatch '[^\x00-\x7f]') {
    # Compare decoded text so non-ASCII case pairs also match. Ignore
    # invalid surrounding bytes in the executable or DLL.
    $view = [Text.Encoding]::UTF8.GetString($Payload)
    foreach ($path in $paths) {
        if ($view.Contains($path, $ignoreCase)) { return $true }
    }
    foreach ($start in 0,1) {
        if ($start -ge $Payload.Length) { break }
        $view = [Text.Encoding]::Unicode.GetString($Payload, $start, $Payload.Length - $start)
        foreach ($path in $paths) {
            if ($view.Contains($path, $ignoreCase)) { return $true }
        }
    }
}
return $false
