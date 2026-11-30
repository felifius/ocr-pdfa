# Teste de estresse da tela (lote com muitos arquivos)

Problema relatado (30/11/2026): num lote de ~20 GB a tela ficava preta/travada, embora o
processamento continuasse e terminasse.

## Como reproduzir

```
python3 docs/teste-estresse/gerar.py <pasta>/Entrada 20000 2000      # 20 mil PDFs em 6 mil subpastas
OCR_PDFA_MEDIR=1 ocr-pdfa-manager --pasta <pasta>                    # imprime o tempo dos quadros a cada 2 s
```

`OCR_PDFA_MEDIR` só liga a medição (stderr); sem ela a tela não muda.

## Resultado (Linux, Xvfb, 4 núcleos, modo Leve, 20 mil arquivos / 50 mil páginas)

| | tempo de um quadro da tela | redesenhos |
|---|---|---|
| v2.0.0 | 9 a 13 s (janela congelada; no Windows vira "Não respondendo"/tela preta) | 1 por evento |
| v2.0.1 | ~2 ms (máx. 37 ms) | ~7 por segundo |

Memória da tela estável em ~380 MB durante todo o lote. Com 6 mil arquivos a v2.0.0 já levava
~175 ms por quadro.

## Causas e correções (crates/gui)

1. **Fila recalculada a cada quadro, com custo quadrático.** Para cada cabeçalho de pasta a fila
   percorria todos os arquivos de novo (e alocava texto em cada passo). Agora filtro, busca, grupos
   e contagens ficam num cache (`CacheFila`) refeito só quando algo muda, em O(n); a ordem por
   pasta/nome só é refeita quando entra ou sai linha; pasta, nome e nome em minúsculas de cada
   linha são calculados uma vez.
2. **Cada evento procurava o arquivo na lista toda.** Índice `nome → linha` (HashMap).
3. **Um redesenho por evento** (várias por página). Agora os eventos pedem redesenho em até
   150 ms; o fim do lote redesenha na hora.
4. **Log da tela de até 200 mil caracteres refeito a cada quadro** com o "Ver log" aberto. Agora
   o log guarda as últimas 5.000 linhas e só desenha as visíveis; botão "Copiar" copia tudo.
5. Avisos sem nome de arquivo iam para a última linha que não estava em andamento (com a fila
   pré-carregada, podia ser um arquivo ainda na fila); agora vão para o último que terminou.
