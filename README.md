# OCR PDFA v2 (Rust)

Reescrita em Rust do OCR PDFA MANAGER (Python), agora OCR PDFA v2. Especificação: `ESPECIFICACAO_OCR_PDFA_RUST.md`.

**Estado: Fase 7 (empacotamento).** `empacotar.ps1` monta a pasta final para o usuário
(ver BUILD.md, passo 9); a arquitetura está em `docs/arquitetura.html`. Fase 6: O Máximo usa o PaddleOCR (PP-OCRv6 em
ONNX, pelo ONNX Runtime), que errou ~9x menos que o Tesseract nas páginas difíceis do
benchmark (`docs/benchmark.md`); a página em que ele falha é refeita com o Tesseract best.
Desde a Fase 5: `ocr-pdfa-manager.exe` é o programa do usuário: diagnóstico do
ambiente, configurações, iniciar/cancelar o processamento com progresso (páginas, pág./min,
tempo restante, arquivo atual) e abrir os relatórios, sem console. Desde a Fase 4 o OCR do lote
roda em vários workers ao mesmo tempo (um Tesseract por worker; ver `src/paralelo.rs`).

Desde a Fase 3, `ocr-pdfa-cli` sem argumentos faz o que o
`processar.py` fazia: lê o `Config\config.ini` ao lado do exe, varre a `Entrada`, decide pelo
`Logs\estado.json` o que processar, faz OCR (ou Somente/Remover PDF/A), grava em `Saida`,
move o original para `Backup` e atualiza `relatorio.csv` e `processamento.log`.
`--exportar-excel` gera o `relatorio_paginas.xlsx`.

O OCR roda nas páginas sem texto (Tesseract estático, modelo embutido, imagem só em memória)
e grava um PDF pesquisável: a página original fica intacta e ganha uma camada de texto invisível.

| Modo (`[PERFORMANCE] Modo`) | Modelo (Auto) | dpi |
|---|---|---|
| Leve | fast | 200 |
| Normal | best | 300 |
| Máximo | PaddleOCR (reserva: Tesseract best) | 300 |

`[PERFORMANCE] Modelo=Best` ou `Modelo=Fast` (opcional) força o Tesseract com esse modelo
(no Máximo, troca o PaddleOCR pelo Tesseract). A seção `[ONLINE]`
é aceita e ignorada (o modo Leve deixou de ser online).

```
Cargo.toml              workspace (versões fixadas)
empacotar.ps1           monta dist\OCR_PDFA_v2 (exe, DLLs, config padrão, licenças)
ferramentas/            licencas_rust.py (gera docs/LICENCAS-RUST.md)
rust-toolchain.toml     Rust 1.97.0
.cargo/config.toml      +crt-static no Windows (triplet x64-windows-static)
assets/                 por_best/por_fast.traineddata e ppocrv6_det/rec_small.onnx (baixar, ver BUILD.md),
                        GlyphLessFont.ttf, sRGB-v2-micro.icc, PPOCR_MODEL_LICENSES.md
crates/core/            lib ocr_pdfa_core
  build.rs              linka o Tesseract do vcpkg e confere os modelos
  src/lib.rs            modelos embutidos e perfil (modelo + dpi) de cada modo
  src/config.rs         config.ini: leitura como o configparser e edição preservando comentários
  src/estado.rs         estado.json (ADR-004): formato do Python, gravação atômica, corrompido
  src/scan.rs           varredura recursiva da Entrada
  src/fileops.rs        mover para o Backup (sufixo, volumes diferentes, só-leitura, pastas vazias)
  src/relatorio.rs      relatorio.csv e Excel (com nome alternativo se estiver aberto)
  src/log.rs            processamento.log e erro_execucao.log
  src/lote.rs           o lote (regras do processar.py) e o escritor único (Registro)
  src/paralelo.rs       leitor pdfium → fila limitada → workers de OCR → montador por arquivo
  src/retomada.rs       guarda cada página reconhecida para continuar depois de uma queda
  src/sistema.rs        nº de workers: Jobs, núcleos físicos, RAM livre, disco livre
  src/execucao.rs       o lote inteiro a partir da pasta do programa (usado pela tela e pelo cli)
  src/diagnostico.rs    diagnóstico do ambiente (config, pdfium, modelos, pastas, disco, RAM)
  src/ocr/mod.rs        Imagem, Palavra, trait OcrEngine
  src/ocr/tesseract.rs  binding da API C + motor (modelo da memória, LSTM, PSM 3)
  src/ocr/paddle.rs     PaddleOCR via ONNX Runtime: detecção, recorte, reconhecimento, palavras,
                        e o motor do Máximo (Paddle + Tesseract de reserva por página)
  src/render.rs         pdfium: tem texto? / renderizar em cinza
  src/textlayer.rs      camada de texto invisível (fonte, coordenadas, rotação, CropBox)
  src/pipeline.rs       um arquivo: pular páginas com texto, OCR, PDF/A, gravar atômico
  src/pdfa.rs           aplicar/remover PDF/A-2b (XMP, OutputIntent sRGB, /ID, avisos)
  tests/camada_texto.rs teste ponta a ponta em 5 geometrias de página (+ PaddleOCR)
  tests/metadados.rs    metadados e estrutura iguais antes e depois do OCR e do PDF/A
  examples/ocr_imagem.rs ferramenta do benchmark: OCR de imagens PGM com um motor
docs/benchmark.md       medições (Fase 4: paralelismo; Fase 6: Paddle × Tesseract)
crates/cli/             bin ocr-pdfa-cli
crates/gui/             bin ocr-pdfa-manager (egui; DirectX 12 via wgpu no Windows)
  src/main.rs           janela principal: estado, diagnóstico, processamento, eventos do lote
  src/recado.rs         coluna do recado (frase e botão principal) e problemas por motivo
  src/fila.rs           comandos, abas, lista de arquivos por pasta, detalhes e log
  src/configuracoes.rs  janela Configurações (grava só as chaves editadas)
  src/visual.rs         cores (o que cada uma quer dizer) e fontes (Segoe UI)
```

O crate se chama `ocr_pdfa_core` (não `core`) para não colidir com o `core` da
biblioteca padrão do Rust.

Build e teste: ver [BUILD.md](BUILD.md).

## Licenças de terceiros

- `assets/GlyphLessFont.ttf`: `tessdata/pdf.ttf` do Tesseract 5.5.1 (Apache-2.0), SHA-256
  `c7845420925a23d88ed830a63957b8af85a66a8daf8d9fc90e843673b2ef1a59`.
- `assets/sRGB-v2-micro.icc`: perfil sRGB v2 compacto de saucecontrol/Compact-ICC-Profiles
  (CC0 1.0), SHA-256 `0a8a33aea66a6f154a5642ebe168ef287e73265d9f7b51c42a45e6eedbacda7a`.
- `assets/ppocrv6_det_small.onnx` e `assets/ppocrv6_rec_small.onnx`: PP-OCRv6 small do
  PaddleOCR (Apache-2.0), na conversão ONNX do RapidOCR 3.10.0 (Apache-2.0); atribuição em
  `assets/PPOCR_MODEL_LICENSES.md`.
- `onnxruntime.dll` (distribuído ao lado do exe): ONNX Runtime 1.31.1 da Microsoft (MIT);
  avisos de terceiros no `ThirdPartyNotices.txt` do pacote NuGet.
- `msvcp140*.dll` e `vcruntime140*.dll`: runtime do Visual C++, redistribuível pelos termos
  do Visual Studio (implantação "app-local").
