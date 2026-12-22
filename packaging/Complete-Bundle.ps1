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
$exe = Get-Item -LiteralPath "$release\assdrip.exe"
$desktop = $exe.VersionInfo.ProductVersion
if (!$desktop -or !(Test-Path -LiteralPath "$release\GettingStarted.md" -PathType Leaf)) {
    throw 'Stage the desktop and GettingStarted.md first.'
}
if ((Test-Path -LiteralPath "$release\AssDripEditor") -or (Test-Path -LiteralPath "$release\bundle.json")) {
    throw 'This folder already contains a plugin or manifest. Use a fresh extraction to build another copy.'
}
$classes = Get-Content -Raw -LiteralPath "$BuiltPlugin/Binaries/Win64/UnrealEditor.uclasses" | ConvertFrom-Json
if ($classes.BuildId -cne $BuildId -or !$classes.Modules.AssDripEditor) { throw 'UE class metadata mismatch.' }
function Assert-WindowsBinary([string]$Path, [bool]$IsDll) {
    $stream = [IO.File]::OpenRead($Path)
    try {
        $reader = [System.Reflection.PortableExecutable.PEReader]::new($stream)
        try {
            $headers = $reader.PEHeaders
            if ($headers.IsDll -ne $IsDll -or $headers.CoffHeader.Machine -ne 'Amd64') {
                throw "Unexpected binary type or architecture in $Path"
            }
            if (!$IsDll -and $headers.PEHeader.Subsystem -ne 'WindowsGui') {
                throw 'Expected a Windows GUI executable. A console build opens an extra window.'
            }
        } finally { $reader.Dispose() }
    } finally { $stream.Dispose() }
}
Assert-WindowsBinary $exe.FullName $false
Assert-WindowsBinary "$BuiltPlugin/Binaries/Win64/UnrealEditor-AssDripEditor.dll" $true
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
