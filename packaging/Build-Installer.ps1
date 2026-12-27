#Requires -Version 7.2
[CmdletBinding()]
param(
    [string]$Executable = "$PSScriptRoot/../target/x86_64-pc-windows-msvc/release/assdrip.exe",
    [string]$SigningCertificate
)
$ErrorActionPreference = 'Stop'
$zip = & "$PSScriptRoot/Build-Release.ps1" -Executable $Executable -SigningCertificate $SigningCertificate
$out = Split-Path -Parent $zip
$label = [IO.Path]::GetFileNameWithoutExtension($zip)
$source = Join-Path $out "verify\$label"
$version = (Get-Item "$source/assdrip.exe").VersionInfo.ProductVersion
$setup = Join-Path $out "$label-setup.exe"

$root = Split-Path -Parent $PSScriptRoot
$tools = "$root/target/setup-tools"
[void][IO.Directory]::CreateDirectory($tools)
$archive = "$tools/nsis-3.13.zip"
if (!(Test-Path -LiteralPath $archive)) {
    Invoke-WebRequest 'https://github.com/tauri-apps/binary-releases/releases/download/nsis-3.13/nsis-3.13.zip' -OutFile $archive -MaximumRetryCount 3
}
if ((Get-FileHash $archive).Hash -ne 'BA63DFFC4410EE89193E1CB5A41989991BD77C61068DA17E3156D136B7B0B3D8') {
    throw 'NSIS 3.13 checksum mismatch.'
}
[IO.Compression.ZipFile]::ExtractToDirectory($archive, "$out/tools")

# Verify parent directories before their contents, then uninstall in reverse.
# RMDir leaves non-empty directories alone. Both lists use the same paths.
$checkList = Join-Path $out 'check.nsh'
$removeList = Join-Path $out 'remove.nsh'
$checks = [Collections.Generic.List[string]]::new()
$checks.Add('!insertmacro CheckPayloadPath "Uninstall.exe" 0')
$commands = foreach ($item in (Get-ChildItem -LiteralPath $source -Force -Recurse | Sort-Object FullName)) {
    $relative = [IO.Path]::GetRelativePath($source, $item.FullName)
    if ($relative -notmatch '^[a-zA-Z0-9_.\\-]+$' -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw "Unsupported package path $relative"
    }
    $kind = if ($item.PSIsContainer) { 16 } else { 0 }
    $checks.Add(('!insertmacro CheckPayloadPath "{0}" {1}' -f $relative, $kind))
    $op = if ($item.PSIsContainer) { 'RMDir' } else { 'Delete' }
    '{0} "$INSTDIR\{1}"' -f $op, $relative
}
[array]::Reverse($commands)
Set-Content -LiteralPath $checkList -Value $checks
Set-Content -LiteralPath $removeList -Value $commands
& "$out/tools/nsis-3.13/Bin/makensis.exe" /V2 /WX "/DVERSION=$version" "/DSOURCE=$source" `
    "/DOUTPUT=$setup" "/DREMOVE_LIST=$removeList" "/DCHECK_LIST=$checkList" "/DAPPICON=$root\native\rust\apps\assdrip\icon.ico" "$PSScriptRoot/AssDrip.nsi" | Out-Host
if ($LASTEXITCODE -or !(Test-Path -LiteralPath $setup)) { throw 'NSIS compilation failed.' }
if ($SigningCertificate) {
    & "$PSScriptRoot/Sign-Windows.ps1" -Thumbprint $SigningCertificate -Path $setup
} else {
    Write-Warning 'Unsigned preview installer. Windows may show a SmartScreen warning.'
}
[pscustomobject]@{ Portable = $zip; Installer = $setup }
