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

# A silent first install must refuse an unrelated directory before replacing
# a shipped filename, creating a shortcut or registering an uninstaller.
$occupied = Join-Path $work 'Unrelated files'
$null = [IO.Directory]::CreateDirectory($occupied)
$foreign = Join-Path $occupied 'LICENSE'
[IO.File]::WriteAllText($foreign, 'keep this file')
$refused = Start-Process -FilePath $setup -Wait -PassThru -WindowStyle Hidden -ArgumentList "/S /D=$occupied"
if ($refused.ExitCode -ne 1 -or [IO.File]::ReadAllText($foreign) -cne 'keep this file' -or
    @(Get-ChildItem -LiteralPath $occupied -Force).Count -ne 1 -or
    (Test-Path -LiteralPath $shortcut) -or (Test-Path -LiteralPath $registration)) {
    throw 'Expected setup to refuse the non-empty destination without changes.'
}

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
            # Make the old pair distinguishable from the incoming package.
            # Only replace files from this test's new installation.
            $app = Join-Path $dir 'assdrip.exe'
            $kernel = Join-Path $dir 'ad_core.dll'
            [IO.File]::WriteAllText($app, 'previous application')
            [IO.File]::WriteAllText($kernel, 'previous kernel')
            $stage = Join-Path $dir '.assdrip-update'
            $backup = Join-Path $stage 'app.old'
            # The third case fails after withdrawing BOTH original files.
            foreach ($busy in $app, $kernel, "$dir\GettingStarted.md", $backup) {
                if ($busy -eq $backup) {
                    $null = [IO.Directory]::CreateDirectory($stage)
                    [IO.File]::WriteAllText($backup, 'preserve after interruption')
                }
                $handle = if ($busy -ne $backup) { [IO.File]::Open($busy, 'Open', 'Read', 'Read') }
                try {
                    $failed = Start-Process -FilePath $setup -Wait -PassThru -WindowStyle Hidden -ArgumentList '/S'
                } finally {
                    if ($handle) { $handle.Dispose() }
                }
                if ($failed.ExitCode -ne 1 -or [IO.File]::ReadAllText($app) -cne 'previous application' -or
                    [IO.File]::ReadAllText($kernel) -cne 'previous kernel') {
                    throw "Failed upgrade lost the previous pair with $busy in use."
                }
                if ($busy -eq $backup) {
                    if ([IO.File]::ReadAllText($backup) -cne 'preserve after interruption') {
                        throw 'Setup damaged a previous recovery directory.'
                    }
                    [IO.File]::Delete($backup)
                    [IO.Directory]::Delete($stage)
                } elseif (Test-Path -LiteralPath $stage) {
                    throw 'Failed upgrade left a staging directory.'
                }
            }
            # Keep all files inside this disposable test tree. An upgrade or
            # removal must never follow a redirected directory inside the app.
            $notices = Join-Path $dir 'licenses\blood'
            $saved = Join-Path $work 'Saved notices'
            $outside = Join-Path $work 'Unrelated notices'
            $null = [IO.Directory]::CreateDirectory($outside)
            [IO.File]::WriteAllText("$outside\LICENSE", 'preserve')
            [IO.Directory]::Move($notices, $saved)
            try {
                $null = New-Item -ItemType Junction -Path $notices -Target $outside
                foreach ($program in $setup, "$dir\Uninstall.exe") {
                    # Run the uninstaller in place so its exit code is observable.
                    $options = if ($program -eq $setup) { '/S' } else { "/S _?=$dir" }
                    $failed = Start-Process -FilePath $program -Wait -PassThru -WindowStyle Hidden -ArgumentList $options
                    if ($failed.ExitCode -ne 1 -or [IO.File]::ReadAllText("$outside\LICENSE") -cne 'preserve' -or
                        @(Get-ChildItem -LiteralPath $outside -Force).Count -ne 1 -or
                        [IO.File]::ReadAllText($app) -cne 'previous application' -or
                        [IO.File]::ReadAllText($kernel) -cne 'previous kernel' -or (Test-Path -LiteralPath $stage)) {
                        throw 'Expected a redirected package directory to block setup and uninstall before any changes.'
                    }
                }
            } finally {
                if (Test-Path -LiteralPath $notices) {
                    if ((Get-Item -LiteralPath $notices).LinkType -cne 'Junction') { throw 'Unexpected notices path.' }
                    [IO.Directory]::Delete($notices)
                }
                [IO.Directory]::Move($saved, $notices)
            }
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
Write-Output "Verified $($files.Count) portable and installed files, Start shortcut, four failed upgrades, redirect protection, reinstall, uninstall and user file preservation."
