#Requires -Version 7.2
<#
.SYNOPSIS
Collect notices from the same locked Windows dependencies as the desktop.
.DESCRIPTION
Run after Build-Desktop.ps1. Reads Cargo's local crates.io sources and the
Studio npm installation. No network, extra build tools or package updates.
The report includes the checked-in notices for crates published without
their repository licenses. Dependencies are a conservative inventory of build inputs,
including code that the linker or frontend bundler may ultimately discard.
#>
[CmdletBinding()]
param()
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$ui = Join-Path $root 'apps/assdrip/ui'
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $HOME '.cargo' }
$registries = @(Get-ChildItem -LiteralPath "$cargoHome/registry/src" -Directory -Filter 'index.crates.io-*')
$fonts = [ordered]@{}
$packages = [ordered]@{}
$crates = [Collections.Generic.Dictionary[string,string]]::new([StringComparer]::Ordinal)
$sourceLinks = [Collections.Generic.List[string]]::new()

# cargo metadata can also require archives for optional, disabled dependencies.
# Use the actual target tree and read only this registry's selected versions.
$tree = & cargo tree --color never --locked --offline --manifest-path "$root/native/rust/Cargo.toml" --package assdrip `
    --target x86_64-pc-windows-msvc --edges normal,no-proc-macro --prefix none --format '{p}|{l}'
if ($LASTEXITCODE) { throw 'Cannot read the locked Windows dependency tree.' }
foreach ($row in $tree) {
    if ($row -cmatch '^(?:assdrip|ad-[a-z-]+) v[^|]+ \(.+\)\|') { continue }
    if ($row -cnotmatch '^([a-zA-Z0-9_-]+) v([0-9][0-9a-zA-Z.+-]*)\|([a-zA-Z0-9.+()/ -]+?)(?: \(\*\))?$') {
        throw 'Unexpected crate or missing license in the Windows dependency tree.'
    }
    $name, $version, $license = $Matches[1], $Matches[2], $Matches[3]
    $key = "Cargo $name $version | $license"
    if ($packages.Contains($key)) { continue }
    $folders = @(foreach ($source in $registries) {
        $path = Join-Path $source.FullName "$name-$version"
        if ([IO.File]::Exists("$path/Cargo.toml")) { $path }
    })
    if ($folders.Count -ne 1) { throw "Expected one local crates.io source for $name $version." }
    $packages[$key] = $folders[0]
    $crates.Add("$name $version", $key)
    if ($license -match 'MPL-2\.0') {
        $sourceLinks.Add("https://crates.io/crates/$name/$version")
    }
    if ($name -ceq 'epaint_default_fonts') {
        if ($fonts.Count) { throw 'Multiple editor font versions require separate notice directories.' }
        foreach ($notice in 'egui-icons.txt','emoji-icon-font-mit-license.txt','Hack-Regular.txt','OFL.txt','UFL.txt') {
            $fonts[$notice] = Join-Path $folders[0] "fonts/$notice"
        }
    }
}
if (!$fonts.Count) { throw 'Missing epaint_default_fonts in the editor dependency tree.' }

$lock = Get-Content -Raw -LiteralPath "$ui/package-lock.json" | ConvertFrom-Json -AsHashtable
foreach ($entry in $lock.packages.GetEnumerator()) {
    $package = $entry.Value
    if (!$entry.Key.StartsWith('node_modules/') -or $package['link'] -or $package['dev'] -or $package['devOptional']) { continue }
    if ($entry.Key -cnotmatch '^node_modules/((?:@[a-z0-9_-]+/)?[a-z0-9_-][a-z0-9._-]*)$') {
        throw 'Unexpected production package path in the Studio lockfile.'
    }
    $name = $Matches[1]
    $path = Join-Path $ui $entry.Key
    $installed = Get-Content -Raw -LiteralPath "$path/package.json" | ConvertFrom-Json -AsHashtable
    if ($installed.name -cne $name -or $installed.version -cne $package.version -or
        $package.version -cnotmatch '^[0-9][0-9a-zA-Z.+-]*$' -or
        $package.license -cnotmatch '^[a-zA-Z0-9.+()/ -]+$' -or $installed.license -cne $package.license) {
        throw "The Studio installation does not match the lockfile for $name."
    }
    $packages["npm $name $($package.version) | $($package.license)"] = $path
}

function Read-Notice([string]$Path, [string]$Sha256) {
    $file = Get-Item -LiteralPath $Path
    if (($file.Attributes -band [IO.FileAttributes]::ReparsePoint) -or $file.Length -gt 262144) {
        throw "Unexpected license file $($file.Name)."
    }
    $utf8 = [Text.UTF8Encoding]::new($false, $true)
    if ($PSBoundParameters.ContainsKey('Sha256')) {
        $bytes = [IO.File]::ReadAllBytes($file.FullName)
        if ([Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($bytes)) -ne $Sha256) {
            throw "Unexpected SHA-256 for notice $($file.Name)."
        }
        $text = $utf8.GetString($bytes)
    } else {
        $text = [IO.File]::ReadAllText($file.FullName, $utf8)
    }
    if ([string]::IsNullOrWhiteSpace($text) -or $text.Contains([char]0)) { throw "Empty or binary notice $($file.Name)." }
    $normalized = $text.Replace('\\','\').Replace('\','/')
    foreach ($private in $HOME, $root, $cargoHome) {
        if ($normalized.Contains($private.Replace('\','/'), [StringComparison]::OrdinalIgnoreCase)) {
            throw "Local path in notice $($file.Name)."
        }
    }
    $text
}
foreach ($font in $fonts.Values) { $null = Read-Notice $font }

function Add-SourceNotices([string]$Folder, [Collections.IDictionary]$Files) {
    if (!$Files.Count) { throw "No notices for $Folder." }
    foreach ($name in ($Files.Keys | Sort-Object -Culture en-US)) {
        if ($name -cnotmatch '^[A-Za-z0-9][A-Za-z0-9._-]+$') { throw 'Unexpected notice name.' }
        $text = Read-Notice "$PSScriptRoot/notices/$Folder/$name" -Sha256 $Files[$name]
        [void]$texts.AppendLine().AppendLine("[$Folder/$name]").AppendLine($text)
    }
}

$index = [Text.StringBuilder]::new()
$texts = [Text.StringBuilder]::new()
[void]$index.AppendLine(@'
AssDrip desktop third-party notices

This inventory covers normal Cargo dependencies for Windows x64, excluding
build scripts and procedural macro edges, and non-development npm packages
of Studio. An entry does not imply that every feature or file is shipped.
License expressions come from the package manifests. The appendix includes
license, copyright and notice files from package roots, embedded sources,
shared repositories and the Microsoft WebView2 loader. The epaint_default_fonts directory
contains the editor font notices. A "declaration only" entry has no verified
notice text for that package version.

Find the source packages by name and version on crates.io and npmjs.com.
'@)
if ($sourceLinks.Count) {
    [void]$index.AppendLine('Source packages declaring MPL-2.0')
    foreach ($url in $sourceLinks) { [void]$index.AppendLine($url) }
}
[void]$index.AppendLine()

# Cargo stores the source revision of each published crate. Require the exact
# reviewed version and commit before sharing a repository notice across crates.
$sources = Get-Content -Raw -LiteralPath "$PSScriptRoot/notices/sources.json" | ConvertFrom-Json -AsHashtable
# The minimal Windows rustc component ships its own standard library
# inventory. Preserve the HTML and its copyright holders byte for byte.
$rust = [ordered]@{}
Push-Location $root
try {
    $version = & rustc --version
    if ($LASTEXITCODE -or !$version.StartsWith("rustc $($sources.rust.version) ", [StringComparison]::Ordinal)) {
        throw 'Review the Rust standard library notices for this toolchain.'
    }
    $sysroot = & rustc --print sysroot
    if ($LASTEXITCODE -or !$sysroot) { throw 'Cannot locate Rust standard library notices.' }
} finally {
    Pop-Location
}
$docs = Join-Path $sysroot 'share/doc/rust'
foreach ($name in 'COPYRIGHT-library.html','Apache-2.0.txt','BSD-2-Clause.txt','LLVM-exception.txt','MIT.txt','Unicode-3.0.txt') {
    $path = if ($name -eq 'COPYRIGHT-library.html') { "$docs/$name" } else { "$docs/licenses/$name" }
    $file = Get-Item -LiteralPath $path
    if (($file.Attributes -band [IO.FileAttributes]::ReparsePoint) -or $file.Length -gt 524288 -or
        (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash -ne $sources.rust.files[$name]) {
        throw "Unexpected Rust standard library notice $name."
    }
    $rust[$name] = $file.FullName
}
[void]$index.AppendLine("Rust standard library $($sources.rust.version) | See licenses/rust/COPYRIGHT-library.html")
# Both tools inject runtime helpers into the generated Studio assets. Keep
# the packages classified as build tools and include their original texts.
foreach ($name in 'vite', 'rolldown') {
    $helper = $sources.helpers[$name]
    $folder = "$ui/node_modules/$name"
    $installed = Get-Content -Raw -LiteralPath "$folder/package.json" | ConvertFrom-Json -AsHashtable
    $locked = $lock.packages["node_modules/$name"]
    if (!$locked.dev -or $locked.version -cne $helper.version -or $locked.license -cne 'MIT' -or
        $installed.name -cne $name -or $installed.version -cne $helper.version -or
        $installed.license -cne $locked.license -or $helper.file -cnotmatch '^LICENSE(?:\.md)?$') {
        throw "Review Studio runtime helper from $name."
    }
    $label = "Studio runtime helper from $name $($helper.version) | MIT"
    $notice = Read-Notice "$folder/$($helper.file)" -Sha256 $helper.sha256
    [void]$index.AppendLine($label)
    [void]$texts.AppendLine().AppendLine("----- $label -----").AppendLine().AppendLine($notice)
}
[void]$index.AppendLine()
$covered = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
foreach ($source in $sources.repositories) {
    if ($source.repository -cnotmatch '^[A-Za-z0-9_-]+/([A-Za-z0-9_-]+)$' -or
        $source.revision -cnotmatch '^[a-f0-9]{40}$' -or !$source.crates.Count) {
        throw 'Invalid repository notice source.'
    }
    $folder = $source.repository.Split('/')[1]
    [void]$texts.AppendLine().AppendLine("----- https://github.com/$($source.repository)/tree/$($source.revision) -----")
    foreach ($crate in $source.crates) {
        $key = $crates[$crate]
        if (!$key -or !$covered.Add($key)) { throw "Missing or duplicate crate for notice $crate." }
        $vcs = Get-Content -Raw -LiteralPath "$($packages[$key])/.cargo_vcs_info.json" | ConvertFrom-Json -AsHashtable
        if ($vcs.git.sha1 -cne $source.revision -or $vcs.git['dirty']) {
            throw "Unexpected source revision for $crate."
        }
        [void]$texts.AppendLine("$key | $($source.repository)")
    }
    Add-SourceNotices $folder $source.files
}

# MSVC statically links the x64 loader shipped inside webview2-com-sys.
# Its SDK carries separate terms from those of the Rust bindings.
$sdk = $sources.webview2
$loaderKey = $crates[$sdk.crate]
if (!$loaderKey -or !$covered.Contains($loaderKey) -or $sdk.version -cnotmatch '^\d+\.\d+\.\d+\.\d+$') {
    throw 'Missing WebView2 loader package.'
}
$loader = Join-Path $packages[$loaderKey] 'x64/WebView2LoaderStatic.lib'
if ((Get-FileHash -LiteralPath $loader -Algorithm SHA256).Hash -ne $sdk.loaderSha256) {
    throw 'Unexpected Microsoft WebView2 static loader.'
}
[void]$texts.AppendLine().AppendLine("----- https://www.nuget.org/packages/Microsoft.Web.WebView2/$($sdk.version) -----")
[void]$texts.AppendLine("Bundled with $($sdk.crate) as x64/WebView2LoaderStatic.lib")
Add-SourceNotices 'Microsoft.Web.WebView2' $sdk.files

# These vendored sources have separate terms inside the crate. Require
# the reviewed version even if a newer crate still has the same path.
$embedded = @{}
foreach ($entry in $sources.embedded.GetEnumerator()) {
    $item = $entry.Value
    if (!$crates.ContainsKey($entry.Key) -or $item.path -cnotmatch '^src/[a-z_]+/LICENSE(?:-UNICODE)?$') {
        throw "Review embedded source notices for $($entry.Key)."
    }
    $embedded[$crates[$entry.Key]] = $item
}
$keys = [string[]]$packages.Keys
[Array]::Sort($keys, [StringComparer]::Ordinal)
foreach ($key in $keys) {
    $notices = @(Get-ChildItem -LiteralPath $packages[$key] -File | Where-Object {
        $_.Name -match '^(LICENSE|LICENCE|COPYING|COPYRIGHT|CopyrightNotice|NOTICE|UNLICENSE)(?:[.-][a-z0-9_.-]+)?$'
    } | Sort-Object Name -Culture en-US)
    if (!$notices.Count -and !$covered.Contains($key)) {
        if ($key -cne 'npm client-only 0.0.1 | MIT') { throw "Missing license text for $key." }
        [void]$index.AppendLine("$key | declaration only")
        continue
    }
    [void]$index.AppendLine($key)
    foreach ($file in $notices) {
        [void]$texts.AppendLine().AppendLine("----- $key | $($file.Name) -----").AppendLine()
        [void]$texts.AppendLine((Read-Notice $file.FullName))
    }
    if ($embedded.ContainsKey($key)) {
        $item = $embedded[$key]
        $notice = Read-Notice (Join-Path $packages[$key] $item.path) -Sha256 $item.sha256
        [void]$texts.AppendLine().AppendLine("----- $key | $($item.path) -----").AppendLine().AppendLine($notice)
    }
}
[pscustomobject]@{ Fonts = $fonts; Rust = $rust; Text = $index.AppendLine().Append($texts.ToString()).ToString() }
