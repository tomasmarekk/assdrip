#Requires -Version 7.2
[CmdletBinding()]
param([Parameter(Mandatory)][string]$Installer)
$ErrorActionPreference = 'Stop'
$msi = (Resolve-Path -LiteralPath $Installer).Path
$dir = Join-Path (Split-Path -Parent $msi) 'Test installation'
$shortcut = Join-Path ([Environment]::GetFolderPath('Programs')) 'AssDrip.lnk'
$registration = 'HKCU:\Software\AssDrip\Installer'
foreach ($path in $dir, $shortcut, $registration, "$env:LOCALAPPDATA\AssDrip Studio") {
    if (Test-Path -LiteralPath $path) { throw "Test requires an unused destination. Found $path" }
}
function Invoke-InstallerTest([string]$Mode, [string]$Options) {
    $log = "$msi.$Mode.log"
    $process = Start-Process -FilePath "$env:SystemRoot/System32/msiexec.exe" -Wait -PassThru `
        -WindowStyle Hidden -ArgumentList "/$Mode `"$msi`" /qn /norestart /l*v `"$log`" $Options"
    if ($process.ExitCode) { throw "Installer test failed ($($process.ExitCode)). See $log" }
}
Invoke-InstallerTest i "INSTALLFOLDER=`"$dir`""
try {
    $link = (New-Object -ComObject WScript.Shell).CreateShortcut($shortcut)
    if ($link.TargetPath -ne "$dir\assdrip.exe") { throw 'Incorrect Start menu shortcut.' }
    & "$dir\assdrip.exe" --check-bundle | Out-Host
    if ($LASTEXITCODE) { throw 'Installed bundle is incomplete.' }
    $marker = Join-Path $dir 'user-file.txt'
    Set-Content -LiteralPath $marker -Value 'preserve'
} finally {
    # Uninstall without INSTALLFOLDER, just like Settings > Installed apps.
    Invoke-InstallerTest x ''
}
foreach ($path in $shortcut, $registration, "$dir\assdrip.exe", "$dir\AssDripEditor", "$dir\licenses") {
    if (Test-Path -LiteralPath $path) { throw "Uninstall left $path behind." }
}
if ((Get-Content -LiteralPath $marker) -cne 'preserve') { throw 'User file removed.' }
Write-Output 'Verified per-user install, Start menu shortcut, custom path uninstall and user file preservation.'
