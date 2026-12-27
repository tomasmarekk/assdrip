#Requires -Version 7.2
# Share one explicit desktop allowlist between the local UE bundle and the portable release.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Executable,
    [Parameter(Mandatory)][string]$Destination
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$exe = Get-Item -LiteralPath $Executable
& "$PSScriptRoot/Copy-DesktopPair.ps1" -Release $exe.DirectoryName -Destination $Destination -Pair Desktop -Executable $exe.FullName
$files = [ordered]@{
    'assdrip.exe' = $exe.FullName
    'ad_core.dll' = Join-Path $exe.DirectoryName 'ad_core.dll'
    'LICENSE' = "$root/LICENSE"
    'GettingStarted.md' = "$PSScriptRoot/GettingStarted.md"
}
foreach ($notice in 'LICENSE','UNICODE-LICENSE.txt','THIRD-PARTY-NOTICES.md') {
    $files["licenses/blood/$notice"] = "$root/licenses/blood/$notice"
}
$ui = "$root/apps/assdrip/ui"
foreach ($font in 'Geist','IBM-Plex-Mono','Inter') {
    $files["licenses/$font.txt"] = "$ui/vendor/ui/fonts/$font-LICENSE.txt"
}
foreach ($package in 'lucide-react','react','react-dom','react-aria-components','three') {
    $files["licenses/$package.txt"] = "$ui/node_modules/$package/LICENSE"
}
$notices = & "$PSScriptRoot/Get-DesktopNotices.ps1"
foreach ($name in $notices.Rust.Keys) {
    $files["licenses/rust/$name"] = $notices.Rust[$name]
}
foreach ($font in $notices.Fonts.Keys) {
    $files["licenses/epaint_default_fonts/$font"] = $notices.Fonts[$font]
}
foreach ($key in $files.Keys) {
    if ($key -in 'assdrip.exe','ad_core.dll') { continue }
    $dest = Join-Path $Destination $key
    [void][IO.Directory]::CreateDirectory((Split-Path -Parent $dest))
    [IO.File]::Copy($files[$key], $dest)
}
$report = Join-Path $Destination 'licenses/ThirdParty.txt'
[IO.File]::WriteAllText($report, $notices.Text)
$files['licenses/ThirdParty.txt'] = $report
# The caller checks the extracted files against their inputs before launching the desktop.
return $files
