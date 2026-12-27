#Requires -Version 7.2
# Hosted checks for files used by Build-Bundle. UAT runs separately with the licensed editor.
$ErrorActionPreference = 'Stop'
$root = 'unreal/AssDripEditor'
$plugin = Get-Content -Raw "$root/AssDripEditor.uplugin" | ConvertFrom-Json
$module = @($plugin.Modules | Where-Object Name -eq 'AssDripEditor')
if ($module.Count -ne 1 -or $module[0].Type -ne 'Editor' -or
    $plugin.SupportedTargetPlatforms -notcontains 'Win64') {
    throw 'Expected the Win64 editor module'
}
$manifest = Get-Content packaging/plugin-files.txt
foreach ($file in $manifest) {
    if ($file.StartsWith('Binaries/Win64/')) { continue }
    if (!(Test-Path -LiteralPath "$root/$file" -PathType Leaf)) { throw "Missing $file" }
}
foreach ($source in Get-ChildItem "$root/Content/Python" -File -Filter '*.py') {
    if ($manifest -cnotcontains "Content/Python/$($source.Name)") {
        throw "$($source.Name) is missing from the distribution"
    }
}
foreach ($script in 'assdrip_bridge.py', 'assdrip_trial.py') {
    if (!(Select-String -Path "$root/Content/Python/$script" -SimpleMatch -Quiet `
            -Pattern ('adapter_version="' + $plugin.VersionName + '"'))) {
        throw "Adapter version mismatch in $script"
    }
}
foreach ($file in Get-ChildItem packaging, .github/scripts -File -Filter '*.ps1') {
    $errors = $null
    [void][System.Management.Automation.Language.Parser]::ParseFile($file.FullName, [ref]$null, [ref]$errors)
    if ($errors) { throw $errors }
}
python -m compileall -q native/rust/apps/assdrip/src/studio native/rust/crates/ad-project/src "$root/Content/Python"
if ($LASTEXITCODE) { throw 'Invalid Python source' }
Write-Output "Validated AssDripEditor $($plugin.VersionName) source and packaging inputs"
