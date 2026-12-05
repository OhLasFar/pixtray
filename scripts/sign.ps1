# Sign a file with the release certificate (P2 / P5), in CI only.
# Reads the PFX (base64) and its password from $env:SIGN_PFX and
# $env:SIGN_PASSWORD (repository secrets); never prints them.
# Usage: ./scripts/sign.ps1 <file>
param([Parameter(Mandatory = $true)][string]$File)
$ErrorActionPreference = "Stop"
if (-not $env:SIGN_PFX) { throw "SIGN_PFX is not set" }

$signtool = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\signtool.exe" |
    Sort-Object FullName -Descending | Select-Object -First 1
if (-not $signtool) { throw "signtool.exe not found" }

$pfx = Join-Path $env:RUNNER_TEMP "pixtray-sign.pfx"
try {
    [IO.File]::WriteAllBytes($pfx, [Convert]::FromBase64String($env:SIGN_PFX))
    & $signtool.FullName sign /f $pfx /p $env:SIGN_PASSWORD /fd sha256 `
        /tr http://timestamp.digicert.com /td sha256 /d PixTray $File
    if ($LASTEXITCODE -ne 0) { throw "signtool failed ($LASTEXITCODE)" }
    & $signtool.FullName verify /pa $File
    if ($LASTEXITCODE -ne 0) { throw "signature does not verify" }
} finally {
    Remove-Item -Force -ErrorAction SilentlyContinue $pfx
}
