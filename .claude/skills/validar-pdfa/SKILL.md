---
name: validar-pdfa
description: Valida PDFs de saída do OCR PDFA no veraPDF (PDF/A-2b) e confere se cada FAIL bate com um aviso do pdfa::aplicar. Use ao mexer em pdfa.rs ou textlayer.rs, ou quando pedirem para validar PDF/A.
argument-hint: "[pasta ou arquivos PDF]"
---

# Validar PDF/A

Objetivo: provar que o que o programa promete (PDF/A-2b, sem tocar nos metadados) é verdade,
e que todo FAIL do veraPDF tem um aviso correspondente para o usuário.

1. **Entradas.** Use `$ARGUMENTS`. Sem argumento, gere o conjunto de teste com
   `docs/teste-metadados/gerar.py` (4 PDFs: só /Info, com XMP próprio, completo, já PDF/A).
   Nunca envie para fora PDFs reais do Felipe.
2. **Saídas.** Compile `cargo build --release -p ocr_pdfa_cli` e passe cada entrada pelo
   `ocr-pdfa-cli` (modos como em `docs/teste-metadados/rodar.py`: leve, normal, máximo,
   `--somente-pdfa`). Guarde o texto de avisos/correções que o cli imprimir.
3. **veraPDF 1.28.2** (a versão já usada no projeto; pacote `org.verapdf` no Maven Central):
   `verapdf --flavour 2b --format text <saídas>`.
4. **Cruzamento.** Monte uma tabela: arquivo | modo | PASS/FAIL | regras que falharam |
   aviso mostrado. Todo FAIL sem aviso é um achado; todo aviso sem FAIL é ruído a revisar.
   FAILs já conhecidos e esperados: fonte não incorporada, anexo (precisaria PDF/A-3),
   anotação sem /F Print no original (está em `docs/teste-metadados.md`).
5. **Metadados.** Rode `docs/teste-metadados/impressao.py` antes/depois e confirme que só
   mudaram `pdfaid`, o OutputIntent e o extension schema marcado `ocr-pdfa`.
6. Responda em português com a tabela e os achados novos primeiro.
