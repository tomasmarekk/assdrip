#Requires -Version 7.2
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Installer,
    [Parameter(Mandatory)][string]$Portable
)
$ErrorActionPreference = 'Stop'
$setup = (Resolve-Path -LiteralPath $Installer).Path
$zip = (Resolve-Path -LiteralPath $Portable).Path
$work = Join-Path (Split-Path -Parent $setup) "qa-$([guid]::NewGuid().ToString('N').Substring(0,8))"
$dir = Join-Path $work 'Test installation'
$shortcut = Join-Path ([Environment]::GetFolderPath('Programs')) 'AssDrip.lnk'
$registration = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\AssDrip'
foreach ($path in $work, $shortcut, $registration, 'HKCU:\Software\AssDrip\Installer', "$env:LOCALAPPDATA\Programs\AssDrip") {
    if (Test-Path -LiteralPath $path) { throw "Test requires an unused destination. Found $path" }
}
function Invoke-InstallerTest([string]$File, [string]$Options) {
    $process = Start-Process -FilePath $File -Wait -PassThru -WindowStyle Hidden -ArgumentList $Options
    if ($process.ExitCode) { throw "$File failed with code $($process.ExitCode)" }
}

$version = (Get-Item -LiteralPath $setup).VersionInfo.ProductVersion
$label = "AssDrip-$version-win64"
if ((Split-Path -Leaf $zip) -cne "$label.zip" -or (Split-Path -Leaf $setup) -cne "$label-setup.exe") {
    throw 'Unexpected release names or version.'
}
[IO.Compression.ZipFile]::ExtractToDirectory($zip, "$work\portable")
$source = "$work\portable\$label"
$files = @(Get-ChildItem -LiteralPath $source -Recurse -File)
if ((Get-Item "$source\assdrip.exe").VersionInfo.ProductVersion -cne $version) { throw 'Portable version mismatch.' }
& "$source\assdrip.exe" --check-bundle | Out-Host
if ($LASTEXITCODE) { throw 'Portable bundle is incomplete.' }

# NSIS takes the entire trailing /D value, including spaces, without quotes.
Invoke-InstallerTest $setup "/S /D=$dir"
try {
    $link = (New-Object -ComObject WScript.Shell).CreateShortcut($shortcut)
    if ($link.TargetPath -ne "$dir\assdrip.exe") { throw 'Incorrect Start menu shortcut.' }
    $entry = Get-ItemProperty -LiteralPath $registration
    if ($entry.InstallLocation -ne $dir -or $entry.DisplayVersion -ne $version -or
        $entry.UninstallString -ne ('"{0}\Uninstall.exe"' -f $dir)) { throw 'Incorrect uninstall registration.' }
    $marker = Join-Path $dir 'user-file.txt'
    foreach ($pass in 'install', 'reinstall') {
        if (@(Get-ChildItem -LiteralPath $dir -Recurse -File).Count -ne $files.Count + 1) {
            throw "Unexpected file count after $pass."
        }
        foreach ($file in $files) {
            $relative = [IO.Path]::GetRelativePath($source, $file.FullName)
            if ((Get-FileHash -LiteralPath "$dir\$relative").Hash -ne (Get-FileHash -LiteralPath $file.FullName).Hash) {
                throw "$pass changed $relative"
            }
        }
        & "$dir\assdrip.exe" --check-bundle | Out-Host
        if ($LASTEXITCODE) { throw 'Installed bundle is incomplete.' }
        if ($pass -eq 'install') {
            Set-Content -LiteralPath "$dir\GettingStarted.md" -Value 'repair me'
            Invoke-InstallerTest $setup '/S'
        }
    }
    Set-Content -LiteralPath $marker -Value 'preserve'
} finally {
    Invoke-InstallerTest "$dir\Uninstall.exe" '/S'
}
foreach ($path in $shortcut, $registration, "$dir\AssDripEditor", "$dir\licenses") {
    if (Test-Path -LiteralPath $path) { throw "Uninstall left $path behind." }
}
if ((Get-Content -LiteralPath $marker) -cne 'preserve' -or @(Get-ChildItem $dir -Force).Count -ne 1) {
    throw 'Expected only the user file after uninstall.'
}
Write-Output "Verified $($files.Count) portable and installed files, Start shortcut, reinstall, uninstall and user file preservation."
