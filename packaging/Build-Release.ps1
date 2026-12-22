#Requires -Version 7.2
# Portable release and verified input for the Windows installer.
[CmdletBinding()]
param(
    [string]$Executable = "$PSScriptRoot/../target/x86_64-pc-windows-msvc/release/assdrip.exe",
    [string]$SigningCertificate
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$exe = Get-Item -LiteralPath $Executable
$metadata = & cargo metadata --manifest-path "$root/Cargo.toml" --format-version 1 --no-deps --locked | ConvertFrom-Json
if ($LASTEXITCODE) { throw 'Cannot read desktop version.' }
$version = ($metadata.packages | Where-Object name -eq 'assdrip').version
$config = Get-Content -Raw -LiteralPath "$root/apps/assdrip/tauri.conf.json" | ConvertFrom-Json
if ($version -cnotmatch '^\d+\.\d+\.\d+$' -or $version -cne $config.version -or
    $version -cne $exe.VersionInfo.ProductVersion -or $exe.VersionInfo.ProductName -cne 'AssDrip') {
    throw 'Cargo, Tauri and the release executable must agree on the AssDrip version.'
}
$label = "AssDrip-$version-win64"
$out = Join-Path "$root/target/releases" ([guid]::NewGuid().ToString('N').Substring(0,12))
$stage = Join-Path $out $label
New-Item -ItemType Directory -Path $stage | Out-Null
$files = [ordered]@{
    'assdrip.exe' = $exe.FullName
    'LICENSE' = "$root/LICENSE"
    'GettingStarted.md' = "$PSScriptRoot/GettingStarted.md"
}
$ui = "$root/apps/assdrip/ui"
foreach ($font in 'Geist','IBM-Plex-Mono','Inter') {
    $files["licenses/$font.txt"] = "$ui/vendor/ui/fonts/$font-LICENSE.txt"
}
foreach ($package in 'lucide-react','react','react-dom','react-aria-components','three') {
    $files["licenses/$package.txt"] = "$ui/node_modules/$package/LICENSE"
}
foreach ($key in $files.Keys) {
    $dest = Join-Path $stage $key
    [void][IO.Directory]::CreateDirectory((Split-Path -Parent $dest))
    Copy-Item -LiteralPath $files[$key] -Destination $dest
}
$pin = Get-Content -Raw "$PSScriptRoot/prebuilt/manifest.json" | ConvertFrom-Json
$archive = "$PSScriptRoot/prebuilt/AssDripEditor-win64.zip"
if ($pin.source_tree -cne (& "$PSScriptRoot/Get-PluginTree.ps1")) {
    throw 'Editor sources changed. Run Build-Bundle.ps1 -RefreshPrebuilt on the UE build machine.'
}
if ($pin.sha256 -ne (Get-FileHash -LiteralPath $archive).Hash) { throw 'Prebuilt editor checksum mismatch.' }
$plugin = "$out/plugin"
[IO.Compression.ZipFile]::ExtractToDirectory($archive, $plugin)
$list = Get-Content "$PSScriptRoot/plugin-files.txt"
if (@(Get-ChildItem -LiteralPath $plugin -File -Recurse -Force).Count -ne $list.Count) {
    throw 'Unexpected prebuilt editor contents.'
}
if ($SigningCertificate) {
    # Sign staged copies first so the bundle hashes cover the signed bytes.
    & "$PSScriptRoot/Sign-Windows.ps1" -Thumbprint $SigningCertificate -Path @(
        "$stage/assdrip.exe", "$plugin/Binaries/Win64/UnrealEditor-AssDripEditor.dll"
    )
    $files['assdrip.exe'] = "$stage/assdrip.exe"
}
& "$PSScriptRoot/Complete-Bundle.ps1" -Release $stage -BuiltPlugin $plugin `
    -EngineVersion $pin.engine -Changelist $pin.changelist -BuildId $pin.build_id
foreach ($key in $list) { $files["AssDripEditor/$key"] = "$plugin/$key" }
$files['bundle.json'] = "$stage/bundle.json"
$zip = Join-Path $out "$label.zip"
[IO.Compression.ZipFile]::CreateFromDirectory($stage, $zip, [IO.Compression.CompressionLevel]::Optimal, $true)
[IO.Compression.ZipFile]::ExtractToDirectory($zip, "$out/verify")
$copy = "$out/verify/$label"
if (@(Get-ChildItem -LiteralPath $copy -Recurse -File).Count -ne $files.Count) { throw 'Unexpected release contents.' }
foreach ($key in $files.Keys) {
    if ((Get-FileHash -LiteralPath "$copy/$key").Hash -ne (Get-FileHash -LiteralPath $files[$key]).Hash) {
        throw "Damaged release file $key"
    }
}
& "$copy/assdrip.exe" --check-bundle | Out-Host
if ($LASTEXITCODE) { throw 'Extracted release failed editor verification.' }
# Explicit pipeline keeps PowerShell waiting for the GUI subsystem process.
$report = & "$copy/assdrip.exe" --inspect-mesh "$root/tests/fixtures/import/panel.glb" | Out-String -Stream
if ($LASTEXITCODE -or $report[0] -notmatch '6 faces .* 2 parts') { throw 'Extracted desktop failed its import check.' }
Write-Output $zip
