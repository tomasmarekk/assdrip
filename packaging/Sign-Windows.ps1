#Requires -Version 7.2
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidatePattern('^[0-9a-fA-F]{40}$')][string]$Thumbprint,
    [Parameter(Mandatory)][string[]]$Path
)
$ErrorActionPreference = 'Stop'
$cert = Get-ChildItem Cert:\CurrentUser\My -CodeSigningCert |
    Where-Object { $_.Thumbprint -eq $Thumbprint -and $_.HasPrivateKey }
if (!$cert -or !$cert.Verify() -or $cert.Subject -eq $cert.Issuer) {
    throw 'Select a trusted code signing certificate with a private key in CurrentUser\My.'
}
$tool = Get-ChildItem "${env:ProgramFiles(x86)}/Windows Kits/10/bin/*/x64/signtool.exe" |
    Sort-Object { [version]$_.Directory.Parent.Name } -Descending | Select-Object -First 1
if (!$tool) { throw 'Install Windows SDK with SignTool.' }
foreach ($file in $Path) {
    & $tool.FullName sign /sha1 $Thumbprint /fd SHA256 /tr http://timestamp.digicert.com /td SHA256 $file | Out-Host
    if ($LASTEXITCODE) { throw "Failed to sign $file" }
    & $tool.FullName verify /pa /tw $file | Out-Host
    if ($LASTEXITCODE) { throw "Invalid signature or missing timestamp on $file" }
    $signature = Get-AuthenticodeSignature -LiteralPath $file
    if ($signature.Status -ne 'Valid' -or $signature.SignerCertificate.Thumbprint -ne $Thumbprint -or
        !$signature.TimeStamperCertificate) { throw "Unexpected publisher or timestamp on $file" }
}
