#Requires -Version 7.2
<#
.SYNOPSIS
Compares Blood's ADM1 and ADC1 validators, readers and writers with a trusted Rust reference build.
.DESCRIPTION
Build the original ad-interchange crate from the reference checkout first.
Use the same toolchain for both rustc and Cargo. Keep the target directory
separate from the candidate's artifacts.
.EXAMPLE
cargo +1.97.0 build --manifest-path ../reference/Cargo.toml --release --locked --target x86_64-pc-windows-msvc -p ad-interchange --target-dir ./target/reference
./tests/differential/Test-Binary.ps1 -ReferenceTarget ./target/reference
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)] [ValidateNotNullOrEmpty()] [string]$ReferenceTarget,
    [ValidateNotNullOrEmpty()] [string]$CoreDir = (Join-Path $PSScriptRoot '../../target/link')
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$target = 'x86_64-pc-windows-msvc'
$reference = (Resolve-Path -LiteralPath $ReferenceTarget).ProviderPath
$release = Join-Path $reference "$target/release"
$rust = (Resolve-Path -LiteralPath "$PSScriptRoot/../../native/rust").ProviderPath
$library = Join-Path $release 'libad_interchange.rlib'
if (-not (Test-Path -LiteralPath $library -PathType Leaf)) {
    throw "Missing $library. Build ad-interchange from the reference checkout with --release --target $target."
}

# Keep the tested DLL beside the test executable so a different copy on PATH
# cannot shadow it. Never write into either input directory.
$temp = Join-Path ([IO.Path]::GetTempPath()) ('assdrip-binary-' + [guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory -Path $temp
try {
    foreach ($name in 'ad_core.dll', 'ad_core.lib') {
        $source = Join-Path $CoreDir $name
        if (-not (Test-Path -LiteralPath $source -PathType Leaf)) {
            throw "Missing $source. Supply a Blood cdylib and its import library via -CoreDir."
        }
        Copy-Item -LiteralPath $source -Destination $temp
    }
    Write-Output "ad_core.dll SHA256=$((Get-FileHash -LiteralPath "$temp/ad_core.dll").Hash)"
    $exe = Join-Path $temp 'binary.exe'
    # Cargo places host proc macros and target crates in separate directories.
    $arguments = @(
        '+1.97.0', '--edition=2024', '--target', $target, '-O',
        '-L', "dependency=$release/deps", '-L', "dependency=$reference/release/deps",
        '-L', "native=$temp", '-L', "dependency=$temp"
    )
    # Compile both candidate crates from this checkout, keeping their names
    # distinct from the original crates and sharing the pinned dependencies.
    $deps = @{}
    foreach ($name in 'glam', 'serde', 'serde_json', 'sha2', 'jsonschema', 'same_file') {
        $files = @(Get-ChildItem -LiteralPath "$release/deps" -File -Filter "lib$name-*.rlib")
        if ($files.Count -ne 1) { throw "Expected one $name rlib in the isolated reference target." }
        $deps[$name] = "$name=$($files[0].FullName)"
    }
    $domain = @(
        '--crate-name', 'new_domain', '--crate-type', 'rlib', '--extern', $deps.glam,
        "$rust/crates/ad-domain/src/lib.rs", '-o', "$temp/libnew_domain.rlib"
    )
    & rustc @arguments @domain
    if ($LASTEXITCODE) { throw 'Failed to build the candidate domain adapter.' }
    $interchange = @(
        '--crate-name', 'new_interchange', '--crate-type', 'rlib',
        '--extern', "ad_domain=$temp/libnew_domain.rlib", '--extern', $deps.glam,
        '--extern', $deps.serde, '--extern', $deps.serde_json, '--extern', $deps.sha2,
        '--extern', $deps.jsonschema, '--extern', $deps.same_file,
        "$rust/crates/ad-interchange/src/lib.rs", '-o', "$temp/libnew_interchange.rlib"
    )
    & rustc @arguments @interchange
    if ($LASTEXITCODE) { throw 'Failed to build the candidate interchange adapter.' }
    $compare = @(
        '--extern', "ad_interchange=$library", '--extern', "new_domain=$temp/libnew_domain.rlib",
        '--extern', "new_interchange=$temp/libnew_interchange.rlib", '-o', $exe,
        "$rust/differential/binary.rs"
    )
    & rustc @arguments @compare
    if ($LASTEXITCODE -ne 0) { throw "rustc failed with exit code $LASTEXITCODE" }
    & $exe (Join-Path $PSScriptRoot '../fixtures')
    if ($LASTEXITCODE -ne 0) { throw "Binary comparison failed with exit code $LASTEXITCODE" }
}
finally {
    Get-ChildItem -LiteralPath $temp -File -Filter '*.rcgu.o' | ForEach-Object {
        Remove-Item -LiteralPath $_.FullName
    }
    foreach ($name in 'binary.exe', 'binary.pdb', 'libnew_domain.rlib', 'libnew_interchange.rlib', 'ad_core.dll', 'ad_core.lib') {
        [IO.File]::Delete((Join-Path $temp $name))
    }
    if (Get-ChildItem -LiteralPath $temp -Force) {
        Write-Warning "Unexpected build artifacts kept in $temp"
    } else {
        [IO.Directory]::Delete($temp)
    }
}
