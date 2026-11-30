# Benchmark

## Fase 6: modo Máximo com PaddleOCR (2026-11-19, container Linux de 4 núcleos, 16 GB)

### Qualidade

Conjunto sintético de páginas difíceis com texto de referência (português jurídico e
administrativo, com acentos, números e datas), geradas e degradadas por script: limpa,
desfocada com ruído, torta 3°, fundo cinza com JPEG forte, fonte pequena a 100 dpi, carimbo
por cima do texto, máquina de escrever com falhas de tinta e "xerox ruim" (tudo junto).
CER = erro por caractere, WER = erro por palavra (distância de edição, espaços normalizados).
Motores em Rust (os mesmos do programa), uma página por vez.

| Página | Tesseract best | PaddleOCR v6 small |
|---|---|---|
| limpa | 0,1% / 0,6% | 0,0% / 0,0% |
| desfocada + ruído | 6,6% / 24,1% | 0,9% / 5,6% |
| torta 3° | 0,3% / 2,1% | 0,1% / 0,5% |
| fundo cinza + JPEG | 0,5% / 2,5% | 0,3% / 1,7% |
| fonte pequena, 100 dpi | 4,9% / 7,0% | 0,5% / 3,2% |
| carimbo | 33,2% / 32,8% | 1,5% / 6,4% |
| máquina de escrever | 0,2% / 1,2% | 0,6% / 4,0% |
| xerox ruim | 7,3% / 27,7% | 1,8% / 11,6% |
| **média (CER / WER)** | **6,6% / 12,3%** | **0,7% / 4,1%** |

- Critério da Fase 6 (Máximo melhor que o Normal nos PDFs difíceis): atendido, ~9x menos
  erro por caractere. Falta repetir com PDFs reais do Felipe.
- O único caso em que o Tesseract foi melhor é o texto monoespaçado de máquina de escrever
  (0,2% contra 0,6%).
- Referência em Python (RapidOCR 3.10 + onnxruntime 1.31.1, mesmos modelos): 0,8% / 4,5%. A
  implementação em Rust ficou igual ou melhor (o recorte das linhas usa superamostragem).
- PP-OCRv6 **tiny** (6 MB em vez de 31 MB): 5,1% / 16,8%, instável no desfoque e no xerox
  (10% e 26%). Ficou o **small**.
- Tamanho da imagem na detecção (lado maior): 2000 px 0,7%; 1600 px 0,8% (−35% no tempo da
  detecção); 1280 px 1,4%. Ficou 2000 px, como no RapidOCR.

### Páginas extremas e o limiar da reserva (Tesseract)

| Página | Confiança do Paddle | Tesseract best | PaddleOCR |
|---|---|---|---|
| ruído forte (σ=60) | 0,86 | 100% | 18,5% |
| desfoque σ=3 | 0,98 | 22,6% | 1,0% |
| 75 dpi | 0,99 | 12,5% | 1,1% |
| JPEG qualidade 5 | 0,91 | 28,4% | 8,6% |
| tinta falhando muito | 0,99 | 0,7% | 0,7% |
| tudo junto | 0,49 | 100% | 90,8% |

O Tesseract não ganhou em nenhuma página, nem com o Paddle a 0,86 de confiança. Por isso a
reserva por confiança ficou em **0,5** (abaixo disso os dois falham); ela continua valendo
quando o Paddle dá erro ou não acha texto na página.

### Tempo e memória (lote)

Lote de 4 PDFs × 3 páginas difíceis, `ocr-pdfa-cli --pasta <dir> --jobs N`, 300 dpi.

| Modo | Workers | Tempo | s/página | Pico de RAM |
|---|---|---|---|---|
| Normal (Tesseract best) | 1 | 67,6 s | 5,6 | 231 MB |
| Normal | 4 | 19,3 s | 1,6 | 476 MB |
| Máximo (PaddleOCR) | 1 | 128,8 s | 10,7 | 742 MB |
| Máximo | 2 | 65,9 s | 5,5 | 1.139 MB |
| Máximo | 4 | 35,7 s | 3,0 | 2.012 MB |

- O Máximo leva ~2x o tempo do Normal e escala bem (3,6x em 4 workers).
- RAM: ~430 MB a mais por worker. Com a arena de memória do ONNX Runtime ligada o pico era
  ~1,4–1,6 GB por worker (≈20% mais rápido); desligada, a memória volta ao sistema a cada
  página. `RAM por worker` do dimensionamento: 600 MB no Máximo.
- 300 × 400 dpi no Máximo: mesmo tempo e mesma qualidade (a detecção trabalha com no máximo
  2000 px), então o Máximo passou para 300 dpi.
- Saída do Máximo validada no veraPDF: PASS PDF/A-2b.

## Fase 4: paralelismo (2026-11-19, container Linux de 4 núcleos, 16 GB)

Lote de 4 PDFs × 3 páginas A4 densas (texto sintético escaneado a 300 dpi, JPEG),
`ocr-pdfa-cli --pasta <dir> --jobs N`, Tesseract sem OpenMP (como o do vcpkg).
Pico de RAM = processo inteiro.

| Modo | Workers | Tempo | Ganho | Pico de RAM |
|---|---|---|---|---|
| Normal (best, 300 dpi) | 1 | 123,6 s | 1,0x | 250 MB |
| Normal | 2 | 62,1 s | 2,0x | 348 MB |
| Normal | 4 | 32,8 s | **3,8x** | 538 MB |
| Leve (fast, 200 dpi) | 1 | 37,3 s | 1,0x | 148 MB |
| Leve | 4 | 10,0 s | **3,7x** | 306 MB |
| Máximo (best, 400 dpi) | 1 | 135,7 s | 1,0x | 347 MB |
| Máximo | 4 | 37,2 s | **3,6x** | 740 MB |

- Critério da Fase 4 (≥ 3x em 4 núcleos): atendido nos três modos.
- RAM a mais por worker: Leve ~55 MB, Normal ~95 MB, Máximo ~130 MB. As estimativas
  usadas para dimensionar (100/180/250 MB) ficam com folga.
- PC de 4 GB com ~1,5 GB livre: Normal → até 5 workers pela RAM, então limitado pelos
  núcleos; pico estimado < 600 MB.
- O texto reconhecido em paralelo é idêntico ao da execução sequencial.
- Os números absolutos são deste container; no PC do Felipe a Fase 0 mediu 5,7 s/página
  (fast, 300 dpi, 1 thread). Falta o benchmark com PDFs reais (seção 11 da especificação).
