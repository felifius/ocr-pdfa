# Build no Windows

Tudo aqui roda **só na máquina de desenvolvimento**. A máquina do usuário recebe só a pasta
`dist\OCR_PDFA_v2` do `empacotar.ps1`: o `OCR_PDFA_v2.exe` e a pasta `bibliotecas` (`pdfium.dll`,
o ONNX Runtime do modo Máximo com as 4 DLLs do Visual C++, LEIAME e licenças).

## Versões fixadas

| Item | Versão | Onde fica fixada |
|---|---|---|
| Rust | 1.97.0 | `rust-toolchain.toml` (o rustup instala sozinho) |
| vcpkg | tag `2026.10.16` (commit `9eec002df1cd109f8f104cd966a763daf9751489`) | `git checkout` no passo 2 |
| Tesseract | 5.5.3 (porta do vcpkg nessa tag) | idem |
| Leptonica | 1.87.0 (porta do vcpkg nessa tag) | idem |
| Modelos `por.traineddata` | tessdata_best e tessdata_fast 4.1.0 (os dois embutidos) | hash SHA-256 no passo 3 |
| pdfium | bblanchon/pdfium-binaries `chromium/8125` | hash SHA-256 no passo 4 |
| Modelos PaddleOCR | PP-OCRv6 small (detecção + reconhecimento), do pacote `rapidocr 3.10.0` do PyPI | hash SHA-256 no passo 3b |
| ONNX Runtime | 1.31.1 (NuGet `Microsoft.ML.OnnxRuntime`), carregado em tempo de execução | hash SHA-256 no passo 4b |
| Crates | `ort =2.0.0-rc.15` (só `load-dynamic`), `pdfium-render =0.9.5`, `lopdf =0.46.0`, `serde_json =1.0.154`, `chrono =0.4.45`, `rust_xlsxwriter =0.101.0`, `vcpkg =0.2.15`, `anyhow =1.0.104` | `Cargo.toml` + `Cargo.lock` |

Triplet: `x64-windows-static` (bibliotecas estáticas e CRT estático `/MT`). O
`.cargo/config.toml` liga `+crt-static`, e é isso que faz o crate `vcpkg` escolher esse triplet.

## 1. Pré-requisitos (uma vez)

PowerShell (não precisa de admin, exceto se o winget pedir para o Build Tools):

```powershell
winget install --id Microsoft.VisualStudio.2022.BuildTools --override "--quiet --wait --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
winget install --id Git.Git
winget install --id Rustlang.Rustup
# feche e abra o PowerShell para atualizar o PATH
rustup --version
```

## 2. vcpkg + Tesseract estático (uma vez, ~20–40 min)

```powershell
git clone https://github.com/microsoft/vcpkg C:\dev\vcpkg
cd C:\dev\vcpkg
git checkout 2026.10.16
.\bootstrap-vcpkg.bat -disableMetrics
.\vcpkg install tesseract:x64-windows-static

# o build.rs do crate core encontra o vcpkg por esta variável
[Environment]::SetEnvironmentVariable("VCPKG_ROOT", "C:\dev\vcpkg", "User")
$env:VCPKG_ROOT = "C:\dev\vcpkg"
```

Conferir: `.\vcpkg list tesseract` deve mostrar `tesseract:x64-windows-static 5.5.3`.

Obs.: a porta do Tesseract traz `curl` e `libarchive` como features padrão e o portfile
exige os dois, então eles entram no link. Não são usados pelo nosso código. Tirá-los
(overlay port) é uma otimização de tamanho para a Fase 7.

## 3. Modelos do Tesseract (best e fast)

Os dois ficam embutidos no exe (~10 MB juntos): best para Normal/Máximo, fast para Leve.

```powershell
cd <pasta do projeto>\ocr-pdfa
Invoke-WebRequest https://raw.githubusercontent.com/tesseract-ocr/tessdata_best/4.1.0/por.traineddata -OutFile assets\por_best.traineddata
Invoke-WebRequest https://raw.githubusercontent.com/tesseract-ocr/tessdata_fast/4.1.0/por.traineddata -OutFile assets\por_fast.traineddata
(Get-FileHash assets\por_best.traineddata -Algorithm SHA256).Hash
# esperado: 711DE9DBB8052067BD42F16B9119967F30BADA80D57E2EF24F65D09F531ADB04
(Get-FileHash assets\por_fast.traineddata -Algorithm SHA256).Hash
# esperado: C4932B937207A9514B7514D518B931A99938C02A28A5A5A553F8599ED58B7DEB
```

Se você já tinha o `assets\por.traineddata` (best) da fase anterior, basta renomeá-lo para
`por_best.traineddata` e baixar só o fast.

## 3b. Modelos do PaddleOCR (modo Máximo)

Também ficam embutidos no exe (~31 MB). Vêm do pacote `rapidocr` do PyPI (um zip com outro
nome), que distribui os modelos oficiais do PaddleOCR já em ONNX (licença Apache-2.0,
detalhes em `assets\PPOCR_MODEL_LICENSES.md`).

```powershell
cd <pasta do projeto>\ocr-pdfa
Invoke-WebRequest https://files.pythonhosted.org/packages/59/07/203065283bba0c5e9c10af3602dc25ab3e59ee54dc2d1d22c8faeabf5ed8/rapidocr-3.10.0-py3-none-any.whl -OutFile $env:TEMP\rapidocr.zip
(Get-FileHash $env:TEMP\rapidocr.zip -Algorithm SHA256).Hash
# esperado: 2FC34E26CD0F48514804A94F8832283039C7334076BFF60768B1FED9AD068050
Expand-Archive $env:TEMP\rapidocr.zip $env:TEMP\rapidocr -Force
Copy-Item $env:TEMP\rapidocr\rapidocr\models\PP-OCRv6_det_small.onnx assets\ppocrv6_det_small.onnx
Copy-Item $env:TEMP\rapidocr\rapidocr\models\PP-OCRv6_rec_small.onnx assets\ppocrv6_rec_small.onnx
(Get-FileHash assets\ppocrv6_det_small.onnx -Algorithm SHA256).Hash
# esperado: 090F04ABCD9D9A7498BC4EBF677E4CB9BDCE1FE4197DDB7E529F1EF44E1FF94F
(Get-FileHash assets\ppocrv6_rec_small.onnx -Algorithm SHA256).Hash
# esperado: 6F327246B50388F3C176AE304BD95767EA6DC0C9AE92153EF8CBE210B3C14884
```

## 4. pdfium

```powershell
Invoke-WebRequest "https://github.com/bblanchon/pdfium-binaries/releases/download/chromium%2F8125/pdfium-win-x64.tgz" -OutFile $env:TEMP\pdfium-win-x64.tgz
(Get-FileHash $env:TEMP\pdfium-win-x64.tgz -Algorithm SHA256).Hash
# esperado: 9A964261760CFF52570AABF038AB346D3A5034DD8B30D0D5FE8861235D356B8B
New-Item -ItemType Directory -Force $env:TEMP\pdfium | Out-Null
tar -xzf $env:TEMP\pdfium-win-x64.tgz -C $env:TEMP\pdfium
```

O `pdfium-render 0.9.5` com a feature `pdfium_latest` espera a API do pdfium 8125, por isso essa versão.

## 4b. ONNX Runtime (modo Máximo)

O PaddleOCR roda pelo ONNX Runtime da Microsoft. Ele não é linkado no exe: o programa carrega
o `onnxruntime.dll` da pasta do exe quando o modo Máximo é usado. Sem ele, o diagnóstico
mostra ALERTA e o Máximo usa o Tesseract best (Leve e Normal não precisam dele).

```powershell
Invoke-WebRequest https://api.nuget.org/v3-flatcontainer/microsoft.ml.onnxruntime/1.31.1/microsoft.ml.onnxruntime.1.31.1.nupkg -OutFile $env:TEMP\onnxruntime.zip
(Get-FileHash $env:TEMP\onnxruntime.zip -Algorithm SHA256).Hash
# esperado: 6871CCBC97F3D5BDB4095A1DCEC33AA78D56F6ED8DE5980EF5FA1D9F2E7C679A
Expand-Archive $env:TEMP\onnxruntime.zip $env:TEMP\onnxruntime -Force
(Get-FileHash $env:TEMP\onnxruntime\runtimes\win-x64\native\onnxruntime.dll -Algorithm SHA256).Hash
# esperado: CB2FA518B18356617F6F9F460C012501DA2819EC7E5C1D80BD8F5DE20492DB0C
```

O `onnxruntime.dll` oficial usa o runtime do Visual C++ (`MSVCP140.dll`, `MSVCP140_1.dll`,
`VCRUNTIME140.dll`, `VCRUNTIME140_1.dll`), que não vem num Windows limpo. A Microsoft permite
copiar essas 4 DLLs para a pasta do programa ("app-local"); elas vêm com o Build Tools:

```powershell
$crt = Get-ChildItem "C:\Program Files*\Microsoft Visual Studio\*\*\VC\Redist\MSVC\*\x64\Microsoft.VC14*.CRT" -Directory -ErrorAction SilentlyContinue | Sort-Object FullName | Select-Object -Last 1
if (-not $crt -and (Test-Path "$env:WINDIR\System32\msvcp140_1.dll")) { $crt = Get-Item "$env:WINDIR\System32" }
$crt.FullName   # tem que mostrar uma pasta; se não mostrar, veja a observação abaixo
```

A busca aceita qualquer versão do Visual Studio (2022, 2026...) e, se não achar a pasta
Redist, usa as DLLs que o Redistribuível do Visual C++ instalou em `C:\Windows\System32`.
O `$crt` vale só na janela do PowerShell onde foi criado: rode este bloco de novo antes
do passo 5 se abrir outra janela.

Obs.: se mesmo assim o comando não achar a pasta, instale o componente "Redistribuíveis do C++" no
Visual Studio Installer (Build Tools → Modificar → Componentes individuais → "MSVC v143 -
VS 2022 C++ x64/x86 build tools" já traz a pasta `Redist` na maioria das instalações).

## 5. Compilar

```powershell
cargo build --release -p ocr_pdfa_cli -p ocr_pdfa_gui
# as DLLs ficam na subpasta "bibliotecas", ao lado do exe (igual à distribuição)
New-Item -ItemType Directory -Force target\release\bibliotecas | Out-Null
Copy-Item $env:TEMP\pdfium\bin\pdfium.dll target\release\bibliotecas\
Copy-Item $env:TEMP\onnxruntime\runtimes\win-x64\native\onnxruntime.dll target\release\bibliotecas\
Copy-Item "$($crt.FullName)\msvcp140.dll", "$($crt.FullName)\msvcp140_1.dll", "$($crt.FullName)\vcruntime140.dll", "$($crt.FullName)\vcruntime140_1.dll" target\release\bibliotecas\
cargo test -p ocr_pdfa_core
```

## 6. Rodar

### A tela (Fase 5)

`target\release\ocr-pdfa-manager.exe` é o programa para o usuário final: abre sem console,
roda o diagnóstico do ambiente ao abrir (config, pdfium, modelos, escrita nas pastas, espaço em
disco, RAM, núcleos). À esquerda uma frase diz o que vai ser feito, com a pasta, a qualidade e o
tipo de saída clicáveis dentro dela, e fica o botão Iniciar/Cancelar; à direita ficam o andamento,
os problemas agrupados por motivo com o que fazer, e a lista de arquivos. Usa o mesmo `Config\config.ini`, `Logs` e `Relatorios` do cli,
na pasta do exe (`--pasta C:\outra\pasta` troca a pasta, para testes).

Fechar a janela durante o processamento cancela: o arquivo em andamento não é gravado e fica
para a próxima execução; os já concluídos ficam.

### Lote (o que o `processar.py` fazia)

Coloque o exe e o `pdfium.dll` na pasta do programa, ao lado de `Config\config.ini`
(o mesmo arquivo do Python serve):

```
OCR_PDFA_v2\
  ocr-pdfa-cli.exe
  pdfium.dll
  Config\config.ini
  Entrada\          PDFs a processar (subpastas são espelhadas em Saida e Backup)
```

```powershell
.\ocr-pdfa-cli.exe                 # processa a Entrada inteira
.\ocr-pdfa-cli.exe --exportar-excel   # Relatorios\relatorio_paginas.xlsx
.\ocr-pdfa-cli.exe --pasta "D:\Outro Lugar\OCR_PDFA_v2"   # outra pasta do programa
.\ocr-pdfa-cli.exe --jobs 2         # troca o Jobs do config só nesta execução (0 = automático)
```

O OCR usa vários workers ao mesmo tempo. O número é o menor entre `Jobs` (0 ou vazio =
automático), os núcleos físicos e `RAM livre × 0,7 / RAM por worker` (Leve ~100 MB,
Normal ~180 MB, Máximo ~250 MB). O resumo mostra a linha `Workers de OCR: ...` com o motivo.
Somente PDF/A e Remover PDF/A continuam um arquivo por vez (são rápidos).

Saídas: `Saida\`, `Backup\` (originais processados com sucesso), `Logs\estado.json`,
`Logs\processamento.log`, `Logs\erro_execucao.log` (só em erro fatal), `Relatorios\relatorio.csv`.
Código de saída: 0 = tudo certo, 2 = algum arquivo deu erro, 1 = erro fatal.

Chave nova opcional no `config.ini` (sem ela vale `Auto`):

```ini
[PERFORMANCE]
Modo=Normal
# Auto (Leve usa fast, Normal/Máximo usam best), Best ou Fast
Modelo=Auto
```

### Um arquivo só

```powershell
# OCR + PDF/A-2b, modo Normal (best, 300 dpi)
.\target\release\ocr-pdfa-cli.exe "C:\caminho\entrada.pdf" "C:\caminho\saida.pdf"
# modo Leve (fast, 200 dpi), PDF comum; --modelo e --dpi trocam o que o modo escolheu
.\target\release\ocr-pdfa-cli.exe "entrada.pdf" "saida.pdf" --modo leve --pdf
.\target\release\ocr-pdfa-cli.exe "entrada.pdf" "saida.pdf" --modelo fast --dpi 300
# Somente PDF/A, sem OCR (SomentePdfa=True)
.\target\release\ocr-pdfa-cli.exe --somente-pdfa "entrada.pdf" "saida.pdf"
# Remover a marcação PDF/A, mantendo os metadados (RemoverPdfa=True)
.\target\release\ocr-pdfa-cli.exe --remover-pdfa "entrada.pdf" "saida.pdf"
```

Use aspas sempre que o caminho tiver espaço. O resumo mostra páginas com OCR, páginas
que já tinham texto, erros e **AVISOs** do que pode impedir a conformidade PDF/A (ex.: fonte
não incorporada no original; o arquivo é gravado mesmo assim, como no Python).

### Testes de ponta a ponta (opcional)

O teste `camada_texto` precisa do pdfium (`PDFIUM_DIR`); o teste do PaddleOCR também precisa
do ONNX Runtime (`ORT_DIR`). O teste `metadados` confere que OCR, Somente PDF/A e Remover
PDF/A não mudam /Info, XMP, idioma, marcadores, rótulos, anexos, anotações nem a imagem
(a parte de OCR também precisa de `PDFIUM_DIR`). Com `VERAPDF` definido, também
valida as saídas PDF/A-2b no veraPDF (instalador em https://verapdf.org, só na máquina de
desenvolvimento). `VERAPDF` deve ser um comando que recebe o PDF e imprime `PASS`/`FAIL`,
por exemplo um `verapdf-2b.cmd` com:

```bat
@"C:\Program Files\veraPDF\verapdf.bat" -f 2b --format text %1
```

```powershell
$env:PDFIUM_DIR = "$env:TEMP\pdfium\bin"
$env:ORT_DIR = (Resolve-Path target\release\bibliotecas).Path   # onde estão onnxruntime.dll e as DLLs do VC++
$env:VERAPDF = "C:\dev\verapdf-2b.cmd"
cargo test --release
```

## 7. Conferir que não depende de nada instalado

No "Developer PowerShell for VS 2022":

```powershell
dumpbin /dependents target\release\ocr-pdfa-cli.exe
dumpbin /dependents target\release\ocr-pdfa-manager.exe
```

Só podem aparecer DLLs do sistema (`KERNEL32.dll`, `WS2_32.dll`, `ADVAPI32.dll`, `bcrypt.dll`,
`CRYPT32.dll`, `USER32.dll`…). **Não** podem aparecer `VCRUNTIME140.dll`, `MSVCP140.dll`,
`tesseract*.dll` nem `leptonica*.dll`. (O `onnxruntime.dll` precisa do `MSVCP140.dll` e do
`VCRUNTIME140.dll`, mas ele não aparece aqui: é carregado só no modo Máximo, e essas DLLs vão
junto na pasta `dist`.)

O `ocr-pdfa-manager.exe` também lista DLLs gráficas e de janela que vêm com todo Windows 10/11
(`d3d12.dll`, `dxgi.dll`, `d3dcompiler_47.dll`, `GDI32.dll`, `SHELL32.dll`, `ole32.dll`,
`dwmapi.dll`, `UxTheme.dll`, `IMM32.dll`…). A tela desenha com DirectX 12 (wgpu); sem placa de
vídeo (VM, Sandbox, área de trabalho remota) o Windows usa o WARP, o DirectX por software, que
também vem no sistema. Shaders são compilados pelo `d3dcompiler_47.dll` do Windows, então não
há `dxcompiler.dll` para distribuir.

## 8. Critério de pronto da Fase 0: Windows limpo

```powershell
powershell -ExecutionPolicy Bypass -File .\empacotar.ps1
```

Isso monta `dist\OCR_PDFA_v2` com só o `OCR_PDFA_v2.exe` e a pasta `bibliotecas`. O Config e as
pastas de trabalho são criados na primeira execução.

Copie a pasta `dist\OCR_PDFA_v2` e um PDF escaneado para um Windows sem nada instalado. O jeito mais fácil
é o **Windows Sandbox** (Windows 10/11 Pro: "Ativar ou desativar recursos do Windows" →
"Área Restrita do Windows"); ele abre sempre limpo, sem Visual C++ Redistributable, Python ou
Tesseract. Rode o exe lá. Se imprimir as palavras, a Fase 0 está pronta.

Critério da Fase 5 (usuário opera sem console), no mesmo Sandbox: dê dois cliques em
`ocr-pdfa-manager.exe`, confira "✔ Diagnóstico OK", ponha PDFs em `Entrada`, clique em
**Iniciar Processamento** e acompanhe páginas, pág./min e tempo restante até o fim. Teste também
Cancelar no meio, Configurações → Salvar (o `config.ini` mantém os comentários) e Abrir Relatórios.

Critério da Fase 6 (modo Máximo), no mesmo Sandbox: o diagnóstico mostra
`PaddleOCR (Máximo)....OK`; com `Modo=Maximo`, processe um PDF difícil e compare o texto
(Ctrl+F no leitor de PDF) com o do modo Normal. Se aparecer ALERTA no PaddleOCR, falta o
`onnxruntime.dll` ou uma das 4 DLLs do Visual C++ na pasta.

## 9. Empacotar (Fase 7)

Depois dos passos 1 a 4b, um comando compila e monta a pasta final:

```powershell
powershell -ExecutionPolicy Bypass -File .\empacotar.ps1 -Zip
```

Resultado: `dist\OCR_PDFA_v2\` (e `dist\OCR_PDFA_v2.zip`) com
`OCR_PDFA_v2.exe` e `bibliotecas\` com `pdfium.dll`, `onnxruntime.dll`, as 4 DLLs do
Visual C++, `LEIAME.txt` para o usuário e `Licencas\`
(crates Rust, pdfium, ONNX Runtime, modelos do PaddleOCR e, com `VCPKG_ROOT` definido, o
copyright de cada biblioteca do vcpkg linkada no exe: Tesseract, Leptonica etc.).
O `config.ini` padrão (`assets\config.padrao.ini`, embutido no exe) e as pastas Entrada, Saida,
Backup, Logs e Relatorios são criados na primeira execução.

O script para com uma mensagem clara se faltar modelo, pdfium, ONNX Runtime ou as DLLs do
Visual C++. A lista de crates (`docs\LICENCAS-RUST.md`) é regenerada com
`cargo metadata --format-version 1 --filter-platform x86_64-pc-windows-msvc --locked | python ferramentas\licencas_rust.py > docs\LICENCAS-RUST.md`.

**Critério de pronto da Fase 7:** copiar `dist\OCR_PDFA_v2` para um Windows 10 e um
Windows 11 limpos (ou o Windows Sandbox de cada um), abrir `OCR_PDFA_v2.exe`, ver
"Diagnóstico OK" (com `PaddleOCR (Máximo)....OK`) e processar um PDF em cada modo.

## Desenvolvimento no Linux (opcional)

A `libtesseract` do Ubuntu vem com OpenMP, que abriria uma thread por núcleo em cada worker.
O cli e a tela se reiniciam sozinhos com `OMP_THREAD_LIMIT=1` para medir o paralelismo como no Windows
(o Tesseract do vcpkg é compilado sem OpenMP, `OPENMP_BUILD=OFF`, padrão do Tesseract).

Para rodar os testes fora do Windows, o `build.rs` linka a `libtesseract` do sistema (dinâmica):

```bash
sudo apt install libtesseract-dev
cargo test
# para o cli e a tela: copie libpdfium.so (pdfium-linux-x64.tgz da mesma tag) para target/release/
# a tela no Linux usa OpenGL (glow) e precisa de: sudo apt install libxkbcommon-x11-0
# modo Máximo: libonnxruntime.so (do mesmo .nupkg do passo 4b, runtimes/linux-x64/native) ao lado do exe
```
