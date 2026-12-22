#Requires -Version 7.2
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Release,
    [Parameter(Mandatory)][string]$BuiltPlugin,
    [Parameter(Mandatory)][string]$EngineVersion,
    [Parameter(Mandatory)][int]$Changelist,
    [Parameter(Mandatory)][string]$BuildId
)
$ErrorActionPreference = 'Stop'
$desktop = (Get-Item -LiteralPath "$release\assdrip.exe").VersionInfo.ProductVersion
if (!$desktop -or !(Test-Path -LiteralPath "$release\GettingStarted.md" -PathType Leaf)) {
    throw 'Stage the desktop and GettingStarted.md first.'
}
if ((Test-Path -LiteralPath "$release\AssDripEditor") -or (Test-Path -LiteralPath "$release\bundle.json")) {
    throw 'This folder already contains a plugin or manifest. Use a fresh extraction to build another copy.'
}
$classes = Get-Content -Raw -LiteralPath "$BuiltPlugin/Binaries/Win64/UnrealEditor.uclasses" | ConvertFrom-Json
if ($classes.BuildId -cne $BuildId -or !$classes.Modules.AssDripEditor) { throw 'UE class metadata mismatch.' }
$stream = [IO.File]::OpenRead("$BuiltPlugin/Binaries/Win64/UnrealEditor-AssDripEditor.dll")
try {
    $reader = [System.Reflection.PortableExecutable.PEReader]::new($stream)
    try {
        if (!$reader.PEHeaders.IsDll -or $reader.PEHeaders.CoffHeader.Machine -ne 'Amd64') {
            throw 'Expected a Win64 editor DLL.'
        }
    } finally { $reader.Dispose() }
} finally { $stream.Dispose() }
$list = Get-Content -LiteralPath "$PSScriptRoot\plugin-files.txt"
foreach ($relative in $list) {
    $dest = "$release\AssDripEditor\$relative"
    [void][IO.Directory]::CreateDirectory((Split-Path -Parent $dest))
    Copy-Item -LiteralPath "$BuiltPlugin\$relative" -Destination $dest
}
$files = [ordered]@{}
$keys = @('assdrip.exe', 'GettingStarted.md') + @($list | ForEach-Object { "AssDripEditor/$_" })
foreach ($key in $keys) {
    $file = Get-Item -LiteralPath (Join-Path $release $key)
    $payload = [Text.Encoding]::Latin1.GetString([IO.File]::ReadAllBytes($file.FullName))
    foreach ($homePath in @($HOME, $HOME.Replace('\','/'), $HOME.Replace('\','\\'))) {
        $wide = [Text.Encoding]::Latin1.GetString([Text.Encoding]::Unicode.GetBytes($homePath))
        if ($payload.Contains($homePath,[StringComparison]::OrdinalIgnoreCase) -or
            $payload.Contains($wide,[StringComparison]::OrdinalIgnoreCase)) {
            throw "Local build path found in $key. Check compiler path mapping."
        }
    }
    $files[$key] = @{sha256=(Get-FileHash -LiteralPath $file.FullName).Hash.ToLowerInvariant(); bytes=$file.Length}
}
$manifest = [ordered]@{
    format='assdrip.bundle/1'
    desktop=$desktop
    engine=$EngineVersion
    changelist=$Changelist
    build_id=$BuildId
    files=$files
}
$manifest | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath "$release\bundle.json" -Encoding utf8NoBOM
& "$release\assdrip.exe" --check-bundle | Out-Host
if ($LASTEXITCODE) { throw 'Incomplete distribution.' }
