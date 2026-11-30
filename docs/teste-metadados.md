# Metadados antes e depois (2026-11-23)

Pergunta: o OCR e o PDF/A mantêm os metadados do PDF iguais?

## Como foi testado

1. `docs/teste-metadados/gerar.py` cria 4 PDFs (página escaneada, página com texto digital):
   - **a**: só /Info, sem XMP;
   - **b**: /Info + XMP (com namespace próprio `empresa:`);
   - **c**: b + idioma pt-BR, marcadores com acento, rótulos de página (i, A-1, A-2), anexo,
     link, preferências de exibição, página com /Rotate 90 e MediaBox deslocada;
   - **d**: c já marcado como PDF/A.
2. `rodar.py` passa cada um pelo cli em 6 modos: Leve, Normal, Máximo, Normal com saída PDF
   comum (`--pdf`), Somente PDF/A e Remover PDF/A (24 saídas).
3. `impressao.py` lê, antes e depois, com uma biblioteca diferente da nossa (pypdf): /Info
   inteiro, cada campo do XMP, catálogo, e por página MediaBox, CropBox, Rotate, anotações e o
   hash de cada imagem. Depois compara.
4. O teste automático `crates/core/tests/metadados.rs` faz a mesma conferência a cada `cargo test`.

## Resultado

Nenhum metadado do usuário mudou em nenhum dos 24 casos. /Info (Título, Autor, Assunto,
Palavras-chave, Criador, Produtor, datas de criação e modificação, chave própria), XMP (inclusive
o namespace próprio e o DocumentID), idioma, marcadores, rótulos, anexo, link, /Rotate, MediaBox
e as imagens (byte a byte) ficaram idênticos.

O que muda, e é o esperado:

| Caso | O que muda |
|---|---|
| Saída PDF/A, arquivo com XMP | entram `pdfaid:part=2` e `pdfaid:conformance=B` no XMP e um OutputIntent sRGB |
| Saída PDF/A, arquivo sem XMP | é criado um XMP com os mesmos valores do /Info (o PDF/A exige os dois iguais) + pdfaid + OutputIntent |
| Remover PDF/A | saem só `pdfaid` e o OutputIntent PDF/A |
| Saída PDF comum (`--pdf`) | nada além da camada de texto |
| Entrada já PDF/A | a marcação é mantida (também com `--pdf`); Somente PDF/A só copia |

Não mudam de propósito: Produtor e data de modificação continuam os do original.

## Achado

No veraPDF, saídas de PDFs com XMP de namespace próprio (`empresa:` no teste) dão FAIL na
regra 6.6.2.3.1: o PDF/A exige que propriedades fora dos esquemas padrão venham descritas num
"extension schema". O mesmo PDF sem o namespace próprio dá PASS. O Python fazia igual (só
injeta o pdfaid). Também dão FAIL, como já se sabia, fonte não incorporada, anexo e link sem a
flag de impressão no original: a marcação PDF/A não converte o conteúdo.
