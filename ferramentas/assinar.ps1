# Assina um exe com o certificado das variáveis SIGN_PFX (arquivo .pfx em base64) e
# SIGN_PFX_PASSWORD (senha). Sem SIGN_PFX, só avisa e deixa o exe como está.
# Uso: ferramentas\assinar.ps1 <caminho do exe>
param([Parameter(Mandatory = $true)][string]$Exe)

$ErrorActionPreference = "Stop"
if (-not $env:SIGN_PFX) {
    Write-Warning "SIGN_PFX não definido: exe sem assinatura."
    return
}
$signtool = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\signtool.exe" -ErrorAction SilentlyContinue | Sort-Object FullName | Select-Object -Last 1
if (-not $signtool) { throw "signtool.exe não encontrado (Windows SDK)" }
$pfx = Join-Path ([System.IO.Path]::GetTempPath()) "ocr-pdfa-assinatura.pfx"
try {
    [System.IO.File]::WriteAllBytes($pfx, [Convert]::FromBase64String(($env:SIGN_PFX -replace '\s', '')))
    # /fd SHA256 + carimbo de tempo: a assinatura continua válida depois que o certificado vencer
    & $signtool.FullName sign /f $pfx /p $env:SIGN_PFX_PASSWORD /fd SHA256 /tr http://timestamp.digicert.com /td SHA256 /d "OCR PDFA v2" $Exe
    if ($LASTEXITCODE -ne 0) { throw "signtool falhou" }
} finally {
    Remove-Item $pfx -ErrorAction SilentlyContinue
}
$a = Get-AuthenticodeSignature $Exe
Write-Host "Assinado por: $($a.SignerCertificate.Subject) (status: $($a.Status))"
