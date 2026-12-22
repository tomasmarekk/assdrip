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
$source = "$out/verify/$label"
$version = (Get-Item "$source/assdrip.exe").VersionInfo.ProductVersion
$msi = Join-Path $out "$label.msi"

# Portable WiX, pinned to the same 3.14.1 binaries as the desktop toolchain.
$root = Split-Path -Parent $PSScriptRoot
$tools = "$root/target/setup-tools"
[void][IO.Directory]::CreateDirectory($tools)
$archive = "$tools/wix314-binaries.zip"
if (!(Test-Path -LiteralPath $archive)) {
    Invoke-WebRequest 'https://github.com/wixtoolset/wix3/releases/download/wix3141rtm/wix314-binaries.zip' -OutFile $archive -MaximumRetryCount 3
}
if ((Get-FileHash $archive).Hash -ne '6AC824E1642D6F7277D0ED7EA09411A508F6116BA6FAE0AA5F2C7DAA2FF43D31') {
    throw 'WiX 3.14.1 checksum mismatch.'
}
$wix = "$out/wix"
[IO.Compression.ZipFile]::ExtractToDirectory($archive, $wix)
& "$wix/candle.exe" -nologo -arch x64 "-dVersion=$version" "-dSource=$source" `
    "-dIcon=$root/apps/assdrip/icon.ico" -out "$out/app.wixobj" "$PSScriptRoot/AssDrip.wxs" | Out-Host
if ($LASTEXITCODE) { throw 'WiX compilation failed.' }
& "$wix/light.exe" -nologo -ext "$wix/WixUIExtension.dll" -cultures:en-us -out $msi "$out/app.wixobj" | Out-Host
if ($LASTEXITCODE) { throw 'MSI linking or validation failed.' }
if ($SigningCertificate) {
    & "$PSScriptRoot/Sign-Windows.ps1" -Thumbprint $SigningCertificate -Path $msi
} else {
    Write-Warning 'Unsigned preview installer. Windows may show a SmartScreen warning.'
}

# An administrative image exercises the embedded cabinet without registering the app.
$image = Join-Path $out 'image'
$log = Join-Path $out 'extract.log'
$process = Start-Process -FilePath "$env:SystemRoot/System32/msiexec.exe" -Wait -PassThru `
    -WindowStyle Hidden -ArgumentList "/a `"$msi`" /qn /norestart TARGETDIR=`"$image`" /l*v `"$log`""
if ($process.ExitCode) { throw "MSI extraction failed ($($process.ExitCode)). See $log" }
$desktop = @(Get-ChildItem -LiteralPath $image -Filter assdrip.exe -Recurse -File)
if ($desktop.Count -ne 1) { throw 'Expected one installed desktop executable.' }
$installed = $desktop[0].DirectoryName
$files = Get-ChildItem $source -Recurse -File
if (@(Get-ChildItem $installed -Recurse -File).Count -ne $files.Count) { throw 'Unexpected MSI file count.' }
foreach ($file in $files) {
    $relative = [IO.Path]::GetRelativePath($source, $file.FullName)
    if ((Get-FileHash "$installed/$relative").Hash -ne (Get-FileHash $file.FullName).Hash) {
        throw "MSI changed $relative"
    }
}
& "$installed/assdrip.exe" --check-bundle | Out-Host
if ($LASTEXITCODE) { throw 'Installed app failed bundle verification.' }
Write-Output $msi
