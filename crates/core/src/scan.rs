//! Varredura da Entrada (`os.walk` + `*.pdf` no Python): recursiva, sem seguir
//! atalhos de pasta, extensão sem diferenciar maiúsculas. Pastas que não abrem são
//! puladas em silêncio, como no `os.walk`.

use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArquivoPdf {
    /// Caminho na Entrada (também é a chave no estado.json).
    pub origem: PathBuf,
    /// Caminho relativo à Entrada (espelhado em Saida e Backup).
    pub relativo: PathBuf,
    /// `Saida/<relativo>`.
    pub destino: PathBuf,
}

/// Lista os PDFs de `entrada` em ordem de caminho (a ordem do `os.walk` não é
/// garantida; a ordenação por páginas vem depois, em `lote`). Entrada inexistente
/// devolve lista vazia.
pub fn listar_pdfs(entrada: &Path, saida: &Path) -> Vec<ArquivoPdf> {
    let mut achados = Vec::new();
    let mut pilha = vec![entrada.to_path_buf()];
    while let Some(pasta) = pilha.pop() {
        let Ok(itens) = fs::read_dir(&pasta) else {
            continue;
        };
        for item in itens.flatten() {
            let Ok(tipo) = item.file_type() else { continue };
            let caminho = item.path();
            if tipo.is_dir() {
                pilha.push(caminho);
            } else if eh_pdf(&caminho) && (tipo.is_file() || caminho.is_file()) {
                achados.push(caminho);
            }
        }
    }
    achados.sort();
    achados
        .into_iter()
        .map(|origem| {
            let relativo = origem
                .strip_prefix(entrada)
                .unwrap_or(&origem)
                .to_path_buf();
            ArquivoPdf {
                destino: saida.join(&relativo),
                relativo,
                origem,
            }
        })
        .collect()
}

fn eh_pdf(p: &Path) -> bool {
    p.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.to_lowercase().ends_with(".pdf"))
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn acha_pdfs_em_subpastas_e_espelha_na_saida() {
        let d = std::env::temp_dir().join(format!("ocrpdfa-scan-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        let entrada = d.join("Entrada");
        fs::create_dir_all(entrada.join("sub").join("fundo")).unwrap();
        for f in [
            "a.pdf",
            "B.PDF",
            "nota.txt",
            "sub/c.Pdf",
            "sub/fundo/d.pdf",
            "sub/x.pdf.bak",
        ] {
            fs::write(entrada.join(f), b"x").unwrap();
        }
        let lista = listar_pdfs(&entrada, &d.join("Saida"));
        let rel: Vec<_> = lista.iter().map(|a| a.relativo.clone()).collect();
        assert_eq!(
            rel,
            [
                PathBuf::from("B.PDF"),
                PathBuf::from("a.pdf"),
                Path::new("sub").join("c.Pdf"),
                Path::new("sub").join("fundo").join("d.pdf"),
            ]
        );
        assert_eq!(lista[2].origem, entrada.join("sub").join("c.Pdf"));
        assert_eq!(lista[2].destino, d.join("Saida").join("sub").join("c.Pdf"));
        assert!(listar_pdfs(&d.join("nao-existe"), &d).is_empty());
        fs::remove_dir_all(&d).unwrap();
    }
}
