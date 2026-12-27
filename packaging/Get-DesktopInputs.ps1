#Requires -Version 7.2
# Packaging derives the dependency inventory from this checkout, including
# Cargo feature choices. A version string alone cannot identify those inputs.
[CmdletBinding()]
param([Collections.IDictionary]$Expected)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$files = @(
    'package.blood', 'package.lock', 'core/package.blood', 'core/package.lock'
    'rust-toolchain.toml', 'native/rust/Cargo.toml', 'native/rust/Cargo.lock'
    'apps/assdrip/ui/package.json', 'apps/assdrip/ui/package-lock.json'
    'apps/assdrip/ui/vendor/ui/package.json'
    foreach ($group in 'apps', 'crates') {
        Get-ChildItem -LiteralPath "$root/native/rust/$group" -Directory | ForEach-Object {
            $manifest = "native/rust/$group/$($_.Name)/Cargo.toml"
            if ([IO.File]::Exists("$root/$manifest")) { $manifest }
        }
    }
)
$hashes = [ordered]@{}
foreach ($file in $files) {
    $hashes[$file] = (Get-FileHash -LiteralPath "$root/$file" -Algorithm SHA256).Hash
}
if (!$PSBoundParameters.ContainsKey('Expected')) { return $hashes }
if (!$Expected -or $Expected.Count -ne $hashes.Count) {
    throw 'Missing or changed desktop dependency inventory. Run Build-Desktop.ps1 again.'
}
foreach ($file in $files) {
    if ($Expected[$file] -isnot [string] -or $Expected[$file] -cne $hashes[$file]) {
        throw "The dependency input $file differs from the tested build. Run Build-Desktop.ps1 again."
    }
}
