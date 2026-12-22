#Requires -Version 7.2
$ErrorActionPreference = 'Stop'
function Install-Checker([string]$Name, [string]$Release, [string]$Digest) {
    $dir = Join-Path $env:RUNNER_TEMP $Name
    $archive = "$dir.zip"
    Invoke-WebRequest "https://github.com/$Release" -OutFile $archive -MaximumRetryCount 3
    if ((Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash -ne $Digest) {
        throw "$Name failed SHA-256 verification"
    }
    Expand-Archive -LiteralPath $archive -DestinationPath $dir
    $exe = @(Get-ChildItem -LiteralPath $dir -Recurse -File -Filter "$Name.exe")
    if ($exe.Count -ne 1) { throw "Expected one $Name executable" }
    Add-Content -LiteralPath $env:GITHUB_PATH -Value $exe[0].DirectoryName
}

Install-Checker actionlint `
    'rhysd/actionlint/releases/download/v1.7.12/actionlint_1.7.12_windows_amd64.zip' `
    '6e7241b51e6817ea6a047693d8e6fed13b31819c9a0dd6c5a726e1592d22f6e9'
Install-Checker gitleaks `
    'gitleaks/gitleaks/releases/download/v8.30.1/gitleaks_8.30.1_windows_x64.zip' `
    'd29144deff3a68aa93ced33dddf84b7fdc26070add4aa0f4513094c8332afc4e'
Install-Checker cargo-audit `
    'rustsec/rustsec/releases/download/cargo-audit/v0.23.0/cargo-audit-x86_64-pc-windows-msvc-v0.23.0.zip' `
    'aafeb61206730029601a72e669a12231f8674427e6248d02f6cb382cb36d56b4'
