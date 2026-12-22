#Requires -Version 7.2
# Public archive. The editor module is compiled on the recipient's UE installation.
[CmdletBinding()]
param(
    [string]$Executable = "$PSScriptRoot/../target/x86_64-pc-windows-msvc/release/assdrip.exe"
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
    'GettingStarted.md' = "$PSScriptRoot/GettingStarted.md"
    'packaging/Setup-Unreal.ps1' = "$PSScriptRoot/Setup-Unreal.ps1"
    'packaging/Build-Plugin.ps1' = "$PSScriptRoot/Build-Plugin.ps1"
    'packaging/plugin-files.txt' = "$PSScriptRoot/plugin-files.txt"
}
$plugin = 'unreal/AssDripEditor'
$sources = & git -C $root ls-files -- $plugin
if ($LASTEXITCODE) { throw 'Cannot enumerate editor source files.' }
foreach ($key in $sources) {
    if ($key -cnotmatch '^unreal/AssDripEditor/(AssDripEditor\.uplugin|Content/Python/\w+\.py|Source/AssDripEditor/[\w/]+\.(h|cpp|Build\.cs))$') {
        throw "Unexpected editor source file $key"
    }
    $files[$key] = Join-Path $root $key
}
foreach ($file in (Get-Content "$PSScriptRoot/plugin-files.txt") + @('Source/AssDripEditor/AssDripEditor.Build.cs')) {
    if (!$file.StartsWith('Binaries/') -and !$files.Contains("$plugin/$file")) { throw "Missing $file" }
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
$report = & "$copy/assdrip.exe" --inspect-mesh "$root/tests/fixtures/import/panel.glb"
if ($LASTEXITCODE -or $report[0] -notmatch '6 faces .* 2 parts') { throw 'Extracted desktop failed its import check.' }
Write-Output $zip
