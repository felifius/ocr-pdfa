# Scripts do benchmark da Fase 6

Python 3 com `numpy`, `opencv-python-headless` e `pillow` (e `rapidocr==3.10.0`
`onnxruntime==1.31.1` só para a referência em Python, `avaliar.py`).

1. `python gerar.py corpus.txt pag` gera as 8 páginas difíceis (`.png` + `.gt.txt`);
   `python extremo.py` gera as 6 extremas em `ext/` (`.pgm`).
2. Converta para PGM (`magick pag\*.png -set filename:f "%t" pgm\%[filename:f].pgm`) e rode
   o motor em Rust: `cargo run --release -p ocr_pdfa_core --example ocr_imagem -- paddle
   <pasta do onnxruntime> saida/rs_paddle pgm/*.pgm` (ou `tess-best` / `tess-fast`).
3. `python cer.py pag rs_tess_best rs_paddle` imprime CER e WER por página
   (as saídas ficam em `saida/<motor>/`; ajuste o caminho no script).
