#Requires -Version 7.2
# Run after packaging/Build-Desktop.ps1 with the same Cargo and npm installations.
[CmdletBinding()]
param()
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
# Use synthetic paths only. A binary may embed a UTF-16LE string at an
# odd byte offset, or a UTF-8 path beyond the Latin1 repertoire.
$scan = Join-Path $root 'packaging/Test-EmbeddedPath.ps1'
foreach ($directory in 'Q:\Sandbox\Tester', 'Q:\Sandbox\Žluť') {
    foreach ($path in $directory, $directory.Replace('\','/'), $directory.Replace('\','\\')) {
        foreach ($encoding in [Text.Encoding]::UTF8, [Text.Encoding]::Unicode) {
            foreach ($value in $path, $path.ToUpperInvariant()) {
                foreach ($prefix in 1,2) {
                    $bytes = [byte[]](@(255) * $prefix + $encoding.GetBytes($value) + @(0,255))
                    if (!(& $scan -Payload $bytes -Directory $directory)) {
                        throw 'An embedded local build path escaped the bundle check.'
                    }
                }
            }
        }
    }
    $other = [Text.Encoding]::UTF8.GetBytes('Q:\Sandbox\Public\artifact')
    if (& $scan -Payload $other -Directory $directory) { throw 'Unrelated path blocked packaging.' }
}

$report = & "$root/packaging/Get-DesktopNotices.ps1"
$expected = 'egui-icons.txt','emoji-icon-font-mit-license.txt','Hack-Regular.txt','OFL.txt','UFL.txt'
foreach ($name in $expected) {
    $file = Get-Item -LiteralPath $report.Fonts[$name]
    if ($file.Name -cne $name -or !$file.Length) { throw "Missing font notice $name." }
}
$parts = $report.Text -split '(?m)^----- ', 2
if ($parts.Count -ne 2) { throw 'Missing notice appendix.' }
$index, $appendix = $parts
if ($report.Text.Contains($HOME, [StringComparison]::OrdinalIgnoreCase) -or
    $report.Text -match '(?i)\b[a-z]:[\\/]+(?:users|windows)[\\/]') {
    throw 'Local path in desktop notices.'
}
$entries = [regex]::Matches($index, '(?m)^(Cargo|npm) (.+?) ([^ ]+) \| ([^|\r\n]+?)( \| declaration only)?\r?$')
$seen = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
$counts = @{ Cargo = 0; npm = 0 }
$declarations = @()
foreach ($entry in $entries) {
    $package = $entry.Groups[1].Value + ' ' + $entry.Groups[2].Value + ' ' + $entry.Groups[3].Value
    if (!$seen.Add($package)) { throw "Repeated entry for $package." }
    $counts[$entry.Groups[1].Value]++
    $included = $appendix.Contains("$package | $($entry.Groups[4].Value) | ")
    if ($included -eq $entry.Groups[5].Success) { throw "Notice status mismatch for $package." }
    if (!$included) { $declarations += "$package | $($entry.Groups[4].Value)" }
}
if ($counts.Cargo -ne 255 -or $counts.npm -ne 19) {
    throw "Review the locked desktop inventory. Found $($counts.Cargo) Cargo and $($counts.npm) npm packages."
}
if ($declarations.Count -ne 1 -or $declarations[0] -cne 'npm client-only 0.0.1 | MIT') {
    throw 'Review packages missing a verified license text.'
}
foreach ($key in 'Cargo epaint_default_fonts ', 'Cargo tauri ', 'Cargo glam ', 'npm react ', 'npm three ', 'npm @tauri-apps/api ') {
    if (!$index.Contains($key)) { throw "Missing dependency $key." }
}
if ($index.Contains('npm typescript ') -or $index.Contains('Cargo tauri-build ')) {
    throw 'Unexpected development or build-only dependency.'
}
$mit = [IO.File]::ReadAllText("$root/apps/assdrip/ui/node_modules/react/LICENSE")
if (!$appendix.Contains($mit)) { throw 'Incomplete React license.' }

# Check that the installer report contains each supplied text in full, once,
# grouped with the precise revision and all the crates it covers.
$notices = Join-Path $root 'packaging/notices'
$sources = Get-Content -Raw -LiteralPath "$notices/sources.json" | ConvertFrom-Json -AsHashtable
if (!$index.Contains("Rust standard library $($sources.rust.version) | See licenses/rust/COPYRIGHT-library.html") -or
    $report.Rust.Count -ne 6 -or $report.Rust.Count -ne $sources.rust.files.Count) {
    throw 'Missing Rust library notices or review required.'
}
foreach ($name in $sources.rust.files.Keys) {
    if ((Get-FileHash -LiteralPath $report.Rust[$name]).Hash -ne $sources.rust.files[$name]) {
        throw "Wrong Rust library notice $name."
    }
}
foreach ($name in 'vite', 'rolldown') {
    $helper = $sources.helpers[$name]
    $label = "Studio runtime helper from $name $($helper.version) | MIT"
    $notice = [IO.File]::ReadAllText("$root/apps/assdrip/ui/node_modules/$name/$($helper.file)")
    if (!$index.Contains($label) -or !$appendix.Contains("$label -----" + [Environment]::NewLine * 2 + $notice)) {
        throw "Missing or incomplete Studio helper notice for $name."
    }
}
if ($sources.embedded.Count -ne 2) { throw 'Review embedded code and data licenses.' }
foreach ($crate in 'regex-syntax 0.8.12', 'tracing-core 0.1.37') {
    $source = $sources.embedded[$crate]
    $entry = $entries | Where-Object { $_.Value.StartsWith("Cargo $crate | ", [StringComparison]::Ordinal) }
    $header = "$($entry.Value.TrimEnd()) | $($source.path) -----" + [Environment]::NewLine * 2
    $offset = $appendix.IndexOf($header, [StringComparison]::Ordinal)
    if ($offset -lt 0 -or $offset -ne $appendix.LastIndexOf($header, [StringComparison]::Ordinal)) {
        throw "Missing or duplicated embedded notice for $crate."
    }
    $body = ($appendix.Substring($offset + $header.Length) -split '(?m)^----- ', 2)[0]
    # Each notice ends in AppendLine, followed by one blank line before the next heading.
    $separator = if ($appendix.Length -eq $offset + $header.Length + $body.Length) { 1 } else { 2 }
    $length = $body.Length - $separator * [Environment]::NewLine.Length
    $bytes = [Text.Encoding]::UTF8.GetBytes($body.Substring(0, $length))
    if ([Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($bytes)) -ne $source.sha256) {
        throw "Incomplete embedded notice for $crate."
    }
}
$texts = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
function Assert-NoticeGroup([string]$Url, [string]$Folder, [Collections.IDictionary]$Files) {
    $start = $appendix.IndexOf("$Url -----", [StringComparison]::Ordinal)
    if ($start -lt 0) { throw "Missing source $Url." }
    $section = ($appendix.Substring($start) -split '(?m)^----- ', 2)[0]
    foreach ($name in $Files.Keys) {
        $relative = "$Folder/$name"
        $label = "[$relative]"
        $text = [IO.File]::ReadAllText("$notices/$relative")
        if (!$texts.Add($relative) -or !$section.Contains($label + [Environment]::NewLine + $text) -or
            $appendix.IndexOf($label, [StringComparison]::Ordinal) -ne $appendix.LastIndexOf($label, [StringComparison]::Ordinal)) {
            throw "Missing, incomplete or duplicated notice $relative."
        }
    }
    $section
}
$crates = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
foreach ($source in $sources.repositories) {
    $url = "https://github.com/$($source.repository)/tree/$($source.revision)"
    $section = Assert-NoticeGroup $url $source.repository.Split('/')[1] $source.files
    foreach ($crate in $source.crates) {
        $entry = $entries | Where-Object { $_.Value.StartsWith("Cargo $crate | ", [StringComparison]::Ordinal) }
        if (!$entry -or !$crates.Add($crate) -or !$section.Contains("$($entry.Value.TrimEnd()) | $($source.repository)")) {
            throw "Missing or unexpected repository notice for $crate."
        }
    }
}
$sdk = $sources.webview2
$section = Assert-NoticeGroup "https://www.nuget.org/packages/Microsoft.Web.WebView2/$($sdk.version)" 'Microsoft.Web.WebView2' $sdk.files
if (!$section.Contains("Bundled with $($sdk.crate) as x64/WebView2LoaderStatic.lib") -or !$crates.Contains($sdk.crate)) {
    throw 'Missing WebView2 loader notice.'
}
foreach ($key in 'accesskit/HEADERS.txt','accesskit/LICENSE.chromium','Microsoft.Web.WebView2/LICENSE.txt','Microsoft.Web.WebView2/NOTICE.txt') {
    if (!$texts.Contains($key)) { throw "Missing supplemental notice $key." }
}
if ($crates.Count -ne 19 -or $sources.repositories.Count -ne 8 -or $texts.Count -ne 15) {
    throw 'Review the supplemental desktop notice inventory.'
}
Write-Output "Checked $($counts.Cargo) Cargo and $($counts.npm) npm packages, $($declarations.Count) declaration only, $($texts.Count) supplemental notices, $($sources.embedded.Count) embedded notices, $($sources.helpers.Count) Studio helper notices and $($expected.Count) font files."
