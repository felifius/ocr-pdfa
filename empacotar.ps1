# Monta a pasta de distribuição do OCR PDFA v2 (Fase 7).
#
# Uso, na pasta do projeto, depois dos passos 1 a 4b do BUILD.md:
#   powershell -ExecutionPolicy Bypass -File .\empacotar.ps1          # pasta dist\OCR_PDFA_v2
#   powershell -ExecutionPolicy Bypass -File .\empacotar.ps1 -Zip     # e também o .zip
#
# O resultado é a pasta para copiar no PC do usuário: o exe e a pasta "bibliotecas",
# nada a instalar.

param(
    [string]$Pdfium = "$env:TEMP\pdfium",
    [string]$Onnx = "$env:TEMP\onnxruntime",
    [string]$Destino = "dist\OCR_PDFA_v2",
    [switch]$Zip
)

$ErrorActionPreference = "Stop"
Set-Location $PSScriptRoot

function Exigir([string]$caminho, [string]$dica) {
    if (-not (Test-Path $caminho)) {
        throw "Não encontrado: $caminho`n$dica"
    }
}

# 1. o que precisa existir antes de compilar
foreach ($m in "por_best.traineddata", "por_fast.traineddata", "ppocrv6_det_small.onnx", "ppocrv6_rec_small.onnx") {
    Exigir "assets\$m" "Veja os passos 3 e 3b do BUILD.md."
}
Exigir "$Pdfium\bin\pdfium.dll" "Veja o passo 4 do BUILD.md (ou passe -Pdfium <pasta>)."
$ortDll = "$Onnx\runtimes\win-x64\native\onnxruntime.dll"
Exigir $ortDll "Veja o passo 4b do BUILD.md (ou passe -Onnx <pasta>)."
# qualquer Visual Studio (2022, 2026...); sem a pasta Redist, as DLLs do Redistribuível em System32
$crt = Get-ChildItem "C:\Program Files*\Microsoft Visual Studio\*\*\VC\Redist\MSVC\*\x64\Microsoft.VC14*.CRT" -Directory -ErrorAction SilentlyContinue | Sort-Object FullName | Select-Object -Last 1
if (-not $crt -and (Test-Path "$env:WINDIR\System32\msvcp140_1.dll")) { $crt = Get-Item "$env:WINDIR\System32" }
if (-not $crt) {
    throw "Não achei as DLLs do Visual C++ (Microsoft.VC143.CRT). Veja o passo 4b do BUILD.md."
}
$dllsCrt = "msvcp140.dll", "msvcp140_1.dll", "vcruntime140.dll", "vcruntime140_1.dll"
foreach ($d in $dllsCrt) { Exigir "$($crt.FullName)\$d" "Pasta do Visual C++ incompleta." }

# 2. compilar
cargo build --release -p ocr_pdfa_cli -p ocr_pdfa_gui
if ($LASTEXITCODE -ne 0) { throw "cargo build falhou" }

# 3. montar a pasta: só o exe e a pasta "bibliotecas" (DLLs, LEIAME, licenças).
#    Config, Entrada, Saida, Backup, Logs e Relatorios são criadas na 1ª execução.
if (Test-Path $Destino) { Remove-Item -Recurse -Force $Destino }
$bib = Join-Path $Destino "bibliotecas"
$lic = Join-Path $bib "Licencas"
foreach ($p in $bib, $lic, "$lic\pdfium", "$lic\vcpkg") {
    New-Item -ItemType Directory -Force $p | Out-Null
}
Copy-Item target\release\ocr-pdfa-manager.exe "$Destino\OCR_PDFA_v2.exe"

# assinatura (opcional): SIGN_PFX = certificado .pfx em base64, SIGN_PFX_PASSWORD = senha
if ($env:SIGN_PFX) {
    $signtool = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\signtool.exe" -ErrorAction SilentlyContinue | Sort-Object FullName | Select-Object -Last 1
    if (-not $signtool) { throw "signtool.exe não encontrado (Windows SDK)" }
    $pfx = Join-Path ([System.IO.Path]::GetTempPath()) "ocr-pdfa-assinatura.pfx"
    try {
        [System.IO.File]::WriteAllBytes($pfx, [Convert]::FromBase64String(($env:SIGN_PFX -replace '\s', '')))
        & $signtool.FullName sign /f $pfx /p $env:SIGN_PFX_PASSWORD /fd SHA256 /tr http://timestamp.digicert.com /td SHA256 /d "OCR PDFA v2" "$Destino\OCR_PDFA_v2.exe"
        if ($LASTEXITCODE -ne 0) { throw "signtool falhou" }
    } finally {
        Remove-Item $pfx -ErrorAction SilentlyContinue
    }
    $a = Get-AuthenticodeSignature "$Destino\OCR_PDFA_v2.exe"
    Write-Host "Assinado por: $($a.SignerCertificate.Subject) (status: $($a.Status))"
} else {
    Write-Warning "SIGN_PFX não definido: exe sem assinatura."
}
Copy-Item "$Pdfium\bin\pdfium.dll" $bib
Copy-Item $ortDll $bib
foreach ($d in $dllsCrt) { Copy-Item "$($crt.FullName)\$d" $bib }
Copy-Item assets\LEIAME.txt $bib
# a versão de linha de comando fica fora do pacote do usuário (está em target\release)

# 4. licenças de terceiros
Copy-Item docs\LICENCAS-RUST.md "$lic\"
Copy-Item assets\PPOCR_MODEL_LICENSES.md "$lic\"
Copy-Item assets\simbolos-LICENCA.txt "$lic\fonte-simbolos-DejaVu.txt"
Copy-Item "$Pdfium\LICENSE" "$lic\pdfium\LICENSE.txt"
if (Test-Path "$Pdfium\licenses") { Copy-Item "$Pdfium\licenses\*" "$lic\pdfium\" }
Copy-Item "$Onnx\LICENSE" "$lic\onnxruntime-LICENSE.txt"
Copy-Item "$Onnx\ThirdPartyNotices.txt" "$lic\onnxruntime-ThirdPartyNotices.txt"
# Tesseract, Leptonica e as bibliotecas de imagem vão linkadas no exe pelo vcpkg
if ($env:VCPKG_ROOT -and (Test-Path "$env:VCPKG_ROOT\installed\x64-windows-static\share")) {
    Get-ChildItem "$env:VCPKG_ROOT\installed\x64-windows-static\share" -Directory | ForEach-Object {
        $c = Join-Path $_.FullName "copyright"
        if (Test-Path $c) { Copy-Item $c "$lic\vcpkg\$($_.Name).txt" }
    }
} else {
    Write-Warning "VCPKG_ROOT não definido: licenças do Tesseract/Leptonica não copiadas."
}

# 5. conferência
$obrigatorios = @("OCR_PDFA_v2.exe") + (@("pdfium.dll", "onnxruntime.dll", "LEIAME.txt") + $dllsCrt | ForEach-Object { "bibliotecas\$_" })
foreach ($o in $obrigatorios) { Exigir (Join-Path $Destino $o) "Falha ao montar a pasta." }
$mb = [math]::Round(((Get-ChildItem $Destino -Recurse -File | Measure-Object Length -Sum).Sum / 1MB), 1)
Write-Host "Pasta pronta: $Destino ($mb MB): OCR_PDFA_v2.exe + bibliotecas\"

if ($Zip) {
    $arquivo = "dist\OCR_PDFA_v2.zip"
    if (Test-Path $arquivo) { Remove-Item $arquivo }
    Compress-Archive -Path $Destino -DestinationPath $arquivo
    Write-Host "Zip: $arquivo"
}
