//! Processamento de um arquivo, em três etapas: renderizar (pdfium, uma thread),
//! reconhecer (OCR, uma por worker) e montar (lopdf). `processar_arquivo` junta as
//! três em sequência; `paralelo.rs` as distribui entre threads.
//!
//! Regras herdadas de `ocr_local.processar_pdf_local`:
//! - página com texto extraível é mantida como está (equivalente ao --skip-text);
//!   se a detecção falhar, a página é tratada como sem texto (vai para o OCR);
//! - palavras com confiança < 0 são descartadas (feito no motor).
//!
//! Diferença intencional (especificação, seção 6): a página original é mantida e
//! só recebe uma camada de texto invisível; nada é rasterizado de novo.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use pdfium_render::prelude::Pdfium;

use crate::ocr::{Imagem, OcrEngine, Palavra};
use crate::{pdfa, render, textlayer};

#[derive(Debug, Clone)]
pub struct Opcoes {
    pub dpi: u32,
    pub idioma: String,
    /// Faz OCR mesmo em páginas que já têm texto.
    pub forcar_ocr: bool,
    /// Marca a saída como PDF/A-2b (OutputType=pdfa).
    pub pdfa: bool,
}

#[derive(Debug, Default)]
pub struct Resumo {
    pub paginas: usize,
    pub com_ocr: usize,
    pub com_texto: usize,
    /// (número da página começando em 1, mensagem)
    pub erros: Vec<(usize, String)>,
    /// Avisos que não impedem a gravação (ex.: o que pode quebrar a conformidade PDF/A).
    pub avisos: Vec<String>,
    /// Só informação, não pede ação (ex.: página refeita com o Tesseract no Máximo).
    pub notas: Vec<String>,
}

/// Resultado de uma página, na ordem do documento.
#[derive(Debug)]
pub enum Pagina {
    /// Já tinha texto: fica como está.
    ComTexto,
    /// Reconhecida: palavras em pixels de uma imagem `largura` x `altura`.
    Ocr {
        palavras: Vec<Palavra>,
        largura: u32,
        altura: u32,
        /// Observação do motor (ex.: refeita com o Tesseract), vai para os avisos.
        aviso: Option<String>,
    },
    /// Falhou (renderizar ou OCR): fica sem camada de texto.
    Erro(String),
}

/// Primeira etapa (pdfium, uma thread só): para cada página, `None` se já tem
/// texto, senão `Some(resultado da renderização)`. `entregar(índice, ...)` é
/// chamado na ordem; devolver `false` interrompe (cancelamento). Páginas com
/// `pular(índice)` (já reconhecidas antes, ver `retomada`) não são entregues.
pub fn renderizar_paginas(
    pdfium: &Pdfium,
    bytes: &[u8],
    op: &Opcoes,
    pular: &dyn Fn(usize) -> bool,
    mut entregar: impl FnMut(usize, usize, Option<Result<Imagem>>) -> bool,
) -> Result<usize> {
    let leitor = pdfium
        .load_pdf_from_byte_slice(bytes, None)
        .map_err(|e| anyhow::anyhow!(render::explicar_erro(&e)))?;
    let total = leitor.pages().len() as usize;
    for (i, pagina) in leitor.pages().iter().enumerate() {
        if pular(i) {
            continue;
        }
        let item = if !op.forcar_ocr && render::pagina_tem_texto(&pagina).unwrap_or(false) {
            None
        } else {
            Some(render::renderizar_cinza(&pagina, op.dpi))
        };
        if !entregar(i, total, item) {
            break;
        }
    }
    Ok(total)
}

/// Última etapa: anexa as camadas de texto às páginas originais, aplica PDF/A
/// (se pedido) e grava `destino` de forma atômica (`.tmp` ao lado e renomeia).
/// Se nada mudou, grava os bytes originais.
pub fn montar(
    bytes: &[u8],
    paginas: Vec<Pagina>,
    destino: &Path,
    pdfa_ligado: bool,
) -> Result<Resumo> {
    let mut doc = lopdf::Document::load_mem(bytes).context("lopdf não abriu o PDF")?;
    let ids: Vec<_> = doc.page_iter().collect();
    ensure!(
        ids.len() == paginas.len(),
        "pdfium vê {} páginas e o lopdf vê {}",
        paginas.len(),
        ids.len()
    );
    let mut resumo = Resumo {
        paginas: paginas.len(),
        ..Default::default()
    };
    let mut fonte = None;
    for (i, pagina) in paginas.into_iter().enumerate() {
        match pagina {
            Pagina::ComTexto => resumo.com_texto += 1,
            Pagina::Erro(e) => resumo.erros.push((i + 1, e)),
            Pagina::Ocr {
                palavras,
                largura,
                altura,
                aviso,
            } => {
                if let Some(a) = aviso {
                    resumo.notas.push(format!("página {}: {a}", i + 1));
                }
                let r = (|| -> Result<()> {
                    let fonte_id = match fonte {
                        Some(id) => id,
                        None => *fonte.insert(textlayer::adicionar_fonte(&mut doc)?),
                    };
                    textlayer::anexar(&mut doc, ids[i], fonte_id, &palavras, largura, altura)
                })();
                match r {
                    Ok(()) => resumo.com_ocr += 1,
                    Err(e) => resumo.erros.push((i + 1, format!("{e:#}"))),
                }
            }
        }
    }

    let marcar = pdfa_ligado && !(resumo.com_ocr == 0 && pdfa::ja_e_pdfa(&doc));
    if marcar {
        // Como no Python: se não der para marcar, grava o PDF comum em vez de perder o arquivo.
        match pdfa::aplicar(&mut doc) {
            Ok(m) => {
                resumo.avisos.extend(m.avisos);
                resumo.notas.extend(m.correcoes);
            }
            Err(e) => resumo
                .avisos
                .push(format!("não foi possível marcar como PDF/A: {e:#}")),
        }
    }
    gravar_atomico(destino, |tmp| {
        if resumo.com_ocr == 0 && !marcar {
            // Nada mudou: grava os bytes originais em vez de reescrever o PDF.
            fs::write(tmp, bytes)?;
        } else {
            salvar(&mut doc, tmp)?;
        }
        Ok(())
    })?;
    Ok(resumo)
}

/// Um arquivo, sequencial (CLI de arquivo avulso e testes): renderiza, faz OCR
/// e monta. Erro numa página não derruba o arquivo: a página fica sem camada de
/// texto e o erro vai para o resumo. `ao_pagina(concluidas, total)` a cada página.
pub fn processar_arquivo(
    pdfium: &Pdfium,
    motor: &mut dyn OcrEngine,
    origem: &Path,
    destino: &Path,
    op: &Opcoes,
    mut ao_pagina: impl FnMut(usize, usize),
) -> Result<Resumo> {
    let bytes = fs::read(origem).with_context(|| format!("lendo {}", origem.display()))?;
    let mut paginas = Vec::new();
    renderizar_paginas(pdfium, &bytes, op, &|_| false, |i, total, item| {
        paginas.push(match item {
            None => Pagina::ComTexto,
            Some(img) => reconhecer(motor, img, &op.idioma),
        });
        ao_pagina(i + 1, total);
        true
    })?;
    montar(&bytes, paginas, destino, op.pdfa)
}

/// Etapa do OCR de uma página (é o que roda nos workers).
pub fn reconhecer(motor: &mut dyn OcrEngine, img: Result<Imagem>, idioma: &str) -> Pagina {
    match img.and_then(|img| {
        let palavras = motor.reconhecer(&img, idioma)?;
        Ok(Pagina::Ocr {
            palavras,
            largura: img.largura,
            altura: img.altura,
            aviso: motor.aviso(),
        })
    }) {
        Ok(p) => p,
        Err(e) => Pagina::Erro(format!("{e:#}")),
    }
}

/// Somente PDF/A (`SomentePdfa=True`): marca sem fazer OCR. Se já é PDF/A, só copia
/// (igual a `converter_para_pdfa`). Devolve os avisos e as correções de conformidade.
pub fn converter_para_pdfa(origem: &Path, destino: &Path) -> Result<pdfa::Marcacao> {
    let bytes = fs::read(origem).with_context(|| format!("lendo {}", origem.display()))?;
    let mut doc = lopdf::Document::load_mem(&bytes).context("lopdf não abriu o PDF")?;
    if pdfa::ja_e_pdfa(&doc) {
        gravar_atomico(destino, |tmp| Ok(fs::write(tmp, &bytes)?))?;
        return Ok(pdfa::Marcacao::default());
    }
    let marcacao = pdfa::aplicar(&mut doc)?;
    gravar_atomico(destino, |tmp| {
        salvar(&mut doc, tmp)?;
        Ok(())
    })?;
    Ok(marcacao)
}

/// Remover PDF/A (`RemoverPdfa=True`): tira só a marcação, mantendo os metadados.
/// Se o arquivo não é PDF/A, só copia (igual a `remover_pdfa`).
pub fn remover_pdfa(origem: &Path, destino: &Path) -> Result<()> {
    let bytes = fs::read(origem).with_context(|| format!("lendo {}", origem.display()))?;
    let mut doc = lopdf::Document::load_mem(&bytes).context("lopdf não abriu o PDF")?;
    if !pdfa::ja_e_pdfa(&doc) {
        return gravar_atomico(destino, |tmp| Ok(fs::write(tmp, &bytes)?));
    }
    pdfa::remover(&mut doc)?;
    gravar_atomico(destino, |tmp| {
        salvar(&mut doc, tmp)?;
        Ok(())
    })
}

/// Salva sem os objetos que ficaram órfãos (ex.: o XMP antigo, que ainda teria
/// `pdfaid` dentro do arquivo depois de remover a marcação).
fn salvar(doc: &mut lopdf::Document, caminho: &Path) -> Result<()> {
    doc.prune_objects();
    doc.save(caminho).context("gravando PDF")?;
    Ok(())
}

/// Escreve em `<destino>.tmp` e renomeia por cima do destino (no Windows o
/// rename substitui o arquivo existente). Se falhar, apaga o temporário.
fn gravar_atomico(destino: &Path, escrever: impl FnOnce(&Path) -> Result<()>) -> Result<()> {
    if let Some(pasta) = destino.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(pasta).with_context(|| format!("criando {}", pasta.display()))?;
    }
    let mut tmp = destino.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    let resultado = escrever(&tmp).and_then(|()| {
        fs::rename(&tmp, destino).with_context(|| format!("renomeando para {}", destino.display()))
    });
    if resultado.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    resultado
}

#[cfg(test)]
mod testes {
    use super::gravar_atomico;

    #[test]
    fn gravacao_atomica_substitui_e_limpa_temporario_em_erro() {
        let dir = std::env::temp_dir().join(format!("ocrpdfa-teste-{}", std::process::id()));
        let destino = dir.join("sub").join("saida.pdf");
        gravar_atomico(&destino, |t| Ok(std::fs::write(t, b"um")?)).unwrap();
        gravar_atomico(&destino, |t| Ok(std::fs::write(t, b"dois")?)).unwrap();
        assert_eq!(std::fs::read(&destino).unwrap(), b"dois");

        let erro = gravar_atomico(&destino, |t| {
            std::fs::write(t, b"parcial")?;
            anyhow::bail!("falhou")
        });
        assert!(erro.is_err());
        assert_eq!(std::fs::read(&destino).unwrap(), b"dois", "destino intacto");
        assert!(
            !dir.join("sub").join("saida.pdf.tmp").exists(),
            "tmp removido"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
