#Requires -Version 7.2
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Engine,
    [string]$BuiltPlugin,
    [switch]$RefreshPrebuilt
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$Engine = (Resolve-Path -LiteralPath $Engine).Path
$version = Get-Content -Raw -LiteralPath "$Engine\Build\Build.version" | ConvertFrom-Json
if ($version.MajorVersion -ne 5 -or $version.MinorVersion -ne 9) { throw 'Expected UE 5.9.' }

Push-Location $root
try {
    $cargoTarget = "$root\target\distribution-build"
    $exe = & "$PSScriptRoot/Build-Desktop.ps1" -TargetDir $cargoTarget -Jobs 4
    $metadata = & cargo metadata --manifest-path "$root/native/rust/Cargo.toml" --format-version 1 --no-deps --locked | ConvertFrom-Json
    if ($LASTEXITCODE) { throw 'Cannot read desktop version.' }
    $desktop = ($metadata.packages | Where-Object name -eq 'assdrip').version
    $label = "AssDrip-$desktop-win64-ue5.9-$($version.Changelist)"
    $dir = Join-Path "$root\target\bundles" ([guid]::NewGuid().ToString('N').Substring(0,12))
    $release = Join-Path $dir $label
    New-Item -ItemType Directory -Path $release | Out-Null
    $files = & "$PSScriptRoot/Copy-DesktopFiles.ps1" -Executable $exe -Destination $release
    & "$PSScriptRoot\Setup-Unreal.ps1" -Release $release -Engine $Engine -BuiltPlugin $BuiltPlugin
    $zip = "$dir\$label.zip"
    [IO.Compression.ZipFile]::CreateFromDirectory($release, "$zip.partial", [IO.Compression.CompressionLevel]::Optimal, $true)
    [IO.Compression.ZipFile]::ExtractToDirectory("$zip.partial","$dir\verification")
    $unpacked = "$dir\verification\$label"
    foreach ($key in $files.Keys) {
        if ((Get-FileHash -LiteralPath "$unpacked/$key").Hash -ne (Get-FileHash -LiteralPath $files[$key]).Hash) {
            throw "Damaged bundle file $key"
        }
    }
    & "$unpacked\assdrip.exe" --check-bundle | Out-Host
    if ($LASTEXITCODE) { throw 'Extracted bundle did not pass verification.' }
    [IO.File]::Move("$zip.partial", $zip)
    if ($RefreshPrebuilt) {
        # Only the allowlisted files that passed the extracted desktop's checks.
        $tree = & "$PSScriptRoot/Get-PluginTree.ps1"
        $archive = "$dir/AssDripEditor-win64.zip"
        [IO.Compression.ZipFile]::CreateFromDirectory("$unpacked/AssDripEditor", $archive)
        $manifest = Get-Content -Raw "$unpacked/bundle.json" | ConvertFrom-Json
        $prebuilt = "$PSScriptRoot/prebuilt"
        [void][IO.Directory]::CreateDirectory($prebuilt)
        Copy-Item -LiteralPath $archive -Destination $prebuilt -Force
        [ordered]@{
            source_tree = $tree
            sha256 = (Get-FileHash $archive).Hash.ToLowerInvariant()
            engine = $manifest.engine
            changelist = $manifest.changelist
            build_id = $manifest.build_id
        } | ConvertTo-Json | Set-Content -LiteralPath "$prebuilt/manifest.json" -Encoding utf8NoBOM
    }
    Write-Output $zip
} finally {
    Pop-Location
}
