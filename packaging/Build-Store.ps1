#Requires -Version 7.2
# Convert the tested public ZIP to a Microsoft Store submission. Never distribute
# the unsigned upload directly. The Store signs packages after certification.
[CmdletBinding(DefaultParameterSetName='Store')]
param(
    [Parameter(Mandatory)][string]$ReleaseZip,
    [Parameter(Mandatory, ParameterSetName='Test')][switch]$TestIdentity,
    [Parameter(Mandatory, ParameterSetName='Store')][string]$IdentityName,
    [Parameter(Mandatory, ParameterSetName='Store')][string]$Publisher,
    [Parameter(Mandatory, ParameterSetName='Store')][string]$PublisherDisplayName
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$sdk = Get-ChildItem "${env:ProgramFiles(x86)}/Windows Kits/10/bin/*/x64/makeappx.exe" |
    Sort-Object { [version]$_.Directory.Parent.Name } -Descending | Select-Object -First 1
if (!$sdk) { throw 'Install Windows SDK with MakeAppx.exe.' }
$version = [version](Get-Content -Raw "$root/apps/assdrip/tauri.conf.json" | ConvertFrom-Json).version
# Store reserves revision 0 and requires a nonzero major, including during preview.
$storeVersion = "$($version.Major + 1).$($version.Minor).$($version.Build).0"
$name = "AssDrip-$version-win64"
$out = Join-Path "$root/target/store" ([guid]::NewGuid().ToString('N').Substring(0,12))
$stage = "$out/package"
New-Item -ItemType Directory -Path $stage | Out-Null
[IO.Compression.ZipFile]::ExtractToDirectory((Resolve-Path -LiteralPath $ReleaseZip).Path, $stage)
$app = "$stage/$name"
$exe = Get-Item -LiteralPath "$app/assdrip.exe"
if ($exe.VersionInfo.ProductName -cne 'AssDrip' -or $exe.VersionInfo.ProductVersion -cne "$version") {
    throw 'Select the release ZIP built for this desktop version.'
}
$manifest = Get-Content -Raw "$app/bundle.json" | ConvertFrom-Json
$expected = @('assdrip.exe', 'GettingStarted.md') + @(
    Get-Content "$PSScriptRoot/plugin-files.txt" | ForEach-Object { "AssDripEditor/$_" }
)
if ($manifest.format -cne 'assdrip.bundle/1' -or $manifest.desktop -cne "$version" -or
    (Compare-Object $expected $manifest.files.PSObject.Properties.Name -CaseSensitive)) {
    throw 'Expected the complete Windows bundle with its editor plugin.'
}
$files = Get-ChildItem -LiteralPath $stage -File -Recurse -Force
foreach ($file in $files) {
    $key = [IO.Path]::GetRelativePath($app, $file.FullName).Replace('\','/')
    if ($key -ceq 'bundle.json' -or $key -cmatch '^licenses/[\w.-]+\.txt$') { continue }
    if ($manifest.files.$key.sha256 -ne (Get-FileHash $file.FullName).Hash) {
        throw "Unexpected or damaged file in release ZIP: $key"
    }
}
foreach ($item in $expected) {
    if (!(Test-Path -LiteralPath "$app/$item" -PathType Leaf)) { throw "Missing $item" }
}

$suffix = 'store-upload'
if ($PSCmdlet.ParameterSetName -eq 'Test') {
    $IdentityName = 'AssDrip.PackagingTest'
    $Publisher = 'CN=AssDrip Packaging Test'
    $PublisherDisplayName = 'AssDrip Packaging Test'
    $suffix = 'test-only'
}
[xml]$xml = Get-Content -Raw "$PSScriptRoot/AppxManifest.xml"
$xml.Package.Identity.Name = $IdentityName
$xml.Package.Identity.Publisher = $Publisher
$xml.Package.Identity.Version = $storeVersion
$xml.Package.Properties.PublisherDisplayName = $PublisherDisplayName
$xml.Package.Applications.Application.Executable = "$name\assdrip.exe"
$xml.Save("$stage/AppxManifest.xml")

Add-Type -AssemblyName System.Drawing
[void][IO.Directory]::CreateDirectory("$stage/Assets")
$icon = [Drawing.Icon]::new("$root/apps/assdrip/icon.ico", 128, 128)
try {
    $source = $icon.ToBitmap()
    try {
        foreach ($size in 44, 50, 150) {
            $bitmap = [Drawing.Bitmap]::new($source, $size, $size)
            try {
                $bitmap.Save("$stage/Assets/Logo$size.png", [Drawing.Imaging.ImageFormat]::Png)
            } finally { $bitmap.Dispose() }
        }
    } finally { $source.Dispose() }
} finally { $icon.Dispose() }

$package = "$out/$name-$suffix.msix"
& $sdk.FullName pack /d $stage /p $package /h SHA256 | Out-Host
if ($LASTEXITCODE) { throw 'MSIX packaging failed.' }
& $sdk.FullName unpack /p $package /d "$out/check" | Out-Host
if ($LASTEXITCODE) { throw 'Cannot unpack MSIX.' }
foreach ($file in $files) {
    $relative = [IO.Path]::GetRelativePath($stage, $file.FullName)
    if ((Get-FileHash "$out/check/$relative").Hash -ne (Get-FileHash $file.FullName).Hash) {
        throw "MSIX changed $relative"
    }
}
Write-Output $package
