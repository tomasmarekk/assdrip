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

# Only remove files we ship. RMDir leaves non-empty directories alone.
$removeList = Join-Path $out 'remove.nsh'
$commands = foreach ($item in (Get-ChildItem -LiteralPath $source -Force -Recurse | Sort-Object FullName -Descending)) {
    $relative = [IO.Path]::GetRelativePath($source, $item.FullName)
    if ($relative -notmatch '^[a-zA-Z0-9_.\\-]+$') { throw "Unsupported package path $relative" }
    $op = if ($item.PSIsContainer) { 'RMDir' } else { 'Delete' }
    '{0} "$INSTDIR\{1}"' -f $op, $relative
}
Set-Content -LiteralPath $removeList -Value $commands
& "$out/tools/nsis-3.13/Bin/makensis.exe" /V2 /WX "/DVERSION=$version" "/DSOURCE=$source" `
    "/DOUTPUT=$setup" "/DREMOVE_LIST=$removeList" "/DAPPICON=$root\apps\assdrip\icon.ico" "$PSScriptRoot/AssDrip.nsi" | Out-Host
if ($LASTEXITCODE -or !(Test-Path -LiteralPath $setup)) { throw 'NSIS compilation failed.' }
if ($SigningCertificate) {
    & "$PSScriptRoot/Sign-Windows.ps1" -Thumbprint $SigningCertificate -Path $setup
} else {
    Write-Warning 'Unsigned preview installer. Windows may show a SmartScreen warning.'
}
[pscustomobject]@{ Portable = $zip; Installer = $setup }
