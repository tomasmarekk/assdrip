#Requires -Version 7.2
# Portable, architecture-specific toolchain for the Windows CI runner.
[CmdletBinding()]
param([Parameter(Mandatory)][string]$Destination)
$ErrorActionPreference = 'Stop'
$file = 'blood-0.0.23-windows-x86_64.zip'
$hash = '5db3eb5c56217271f373b0000e5e6f8943a2eb22bf043af9d9da8aa95a2869dc'
if (Test-Path -LiteralPath $Destination) { throw 'Use an unused toolchain directory.' }
$null = Get-Command clang,lld-link
$dir = New-Item -Path $Destination -ItemType Directory
$zip = Join-Path $dir.FullName $file
Invoke-WebRequest -Uri "https://github.com/anomalyco/blood/releases/download/v0.0.23/$file" -OutFile $zip -MaximumRetryCount 3
if ((Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash -ne $hash) { throw 'Blood archive checksum mismatch.' }
[IO.Compression.ZipFile]::ExtractToDirectory($zip,$dir.FullName)
$bin = Join-Path $dir.FullName 'bin'
if ((& "$bin/blood.exe" --version) -notmatch '^blood 0\.0\.23( |$)' -or $LASTEXITCODE) {
    throw 'Unexpected Blood compiler version.'
}
Write-Output $bin
