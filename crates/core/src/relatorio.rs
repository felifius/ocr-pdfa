//! `Relatorios/relatorio.csv` (acumulativo) e `Relatorios/relatorio_paginas.xlsx`,
//! iguais ao `relatorio.py`.

use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{Context, Result, bail};
use rust_xlsxwriter::{Color, Format, FormatAlign, Table, TableColumn, TableStyle, Workbook};

use crate::log::agora_iso;

const CABECALHO: [&str; 6] = [
    "data",
    "arquivo",
    "status",
    "tempo_segundos",
    "erro",
    "destino",
];

pub struct Relatorio {
    pub csv: PathBuf,
    pub xlsx: PathBuf,
    trava: Mutex<()>,
}

impl Relatorio {
    /// Cria as pastas e o CSV com cabeçalho, se ainda não existir.
    pub fn new(csv: &Path, xlsx: &Path) -> Result<Self> {
        for p in [csv.parent(), xlsx.parent()].into_iter().flatten() {
            fs::create_dir_all(p).with_context(|| format!("criando {}", p.display()))?;
        }
        if !csv.exists() {
            fs::write(csv, linha_csv(&CABECALHO))
                .with_context(|| format!("criando {}", csv.display()))?;
        }
        Ok(Self {
            csv: csv.to_path_buf(),
            xlsx: xlsx.to_path_buf(),
            trava: Mutex::new(()),
        })
    }

    pub fn adicionar(
        &self,
        arquivo: &Path,
        status: &str,
        tempo_s: f64,
        erro: &str,
        destino: &Path,
    ) -> Result<()> {
        let tempo = tempo_python(tempo_s);
        let arquivo = arquivo.to_string_lossy();
        let destino = destino.to_string_lossy();
        let linha = linha_csv(&[&agora_iso(), &arquivo, status, &tempo, erro, &destino]);
        let _g = self.trava.lock().unwrap_or_else(|e| e.into_inner());
        let mut f = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.csv)
            .with_context(|| format!("abrindo {}", self.csv.display()))?;
        f.write_all(linha.as_bytes())
            .with_context(|| format!("gravando {}", self.csv.display()))
    }

    /// Planilha com nome e quantidade de páginas de cada arquivo do CSV.
    /// `contar` devolve as páginas de um PDF (0 se não abrir). Conta pelo caminho
    /// original e, se ele já foi movido, pelo `destino`. Duplicados (mesmo nome)
    /// ficam com o último; 0 páginas sai da lista. Devolve onde salvou.
    pub fn exportar_excel(&self, contar: &dyn Fn(&Path) -> usize) -> Result<PathBuf> {
        let mut candidatos = Vec::new();
        if let Ok(texto) = fs::read_to_string(&self.csv) {
            let mut linhas = ler_csv(&texto).into_iter();
            let cab = linhas.next().unwrap_or_default();
            let col = |nome: &str| cab.iter().position(|c| c == nome);
            let (ca, cd) = (col("arquivo"), col("destino"));
            for l in linhas {
                let campo =
                    |c: Option<usize>| c.and_then(|i| l.get(i)).map(|s| s.trim()).unwrap_or("");
                let arquivo = campo(ca);
                if arquivo.is_empty() {
                    continue;
                }
                let destino = campo(cd);
                let mut paginas = contar(Path::new(arquivo));
                if paginas == 0 && !destino.is_empty() && Path::new(destino).exists() {
                    paginas = contar(Path::new(destino));
                }
                candidatos.push((arquivo.to_owned(), paginas));
            }
        }
        let linhas = normalizar_itens(candidatos);
        salvar_com_fallback(&self.xlsx, &planilha(&linhas)?)
    }
}

/// `round(t, 2)` impresso como o Python (`2.0`, `0.35`, `12.3`).
fn tempo_python(t: f64) -> String {
    format!("{:?}", (t * 100.0).round() / 100.0)
}

/// Uma linha do `csv.writer` padrão: aspas só quando precisa, fim de linha CRLF.
fn linha_csv(campos: &[&str]) -> String {
    let mut s = campos
        .iter()
        .map(|c| {
            if c.contains([',', '"', '\r', '\n']) {
                format!("\"{}\"", c.replace('"', "\"\""))
            } else {
                (*c).to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join(",");
    s.push_str("\r\n");
    s
}

/// Leitor de CSV (aspas, aspas dobradas, quebras de linha dentro de aspas).
fn ler_csv(texto: &str) -> Vec<Vec<String>> {
    let mut linhas = Vec::new();
    let mut linha = Vec::new();
    let mut campo = String::new();
    let mut aspas = false;
    let mut chars = texto.trim_start_matches('\u{feff}').chars().peekable();
    while let Some(c) = chars.next() {
        match (aspas, c) {
            (true, '"') if chars.peek() == Some(&'"') => {
                campo.push('"');
                chars.next();
            }
            (true, '"') => aspas = false,
            (true, c) => campo.push(c),
            (false, '"') => aspas = true,
            (false, ',') => linha.push(std::mem::take(&mut campo)),
            (false, '\r') => {}
            (false, '\n') => {
                linha.push(std::mem::take(&mut campo));
                linhas.push(std::mem::take(&mut linha));
            }
            (false, c) => campo.push(c),
        }
    }
    if !campo.is_empty() || !linha.is_empty() {
        linha.push(campo);
        linhas.push(linha);
    }
    linhas
}

/// `_normalizar_itens` + ordenação: nome do arquivo sem pasta, último vence,
/// 0 páginas remove; ordem alfabética sem diferenciar maiúsculas.
fn normalizar_itens(itens: Vec<(String, usize)>) -> Vec<(String, usize)> {
    let mut ordem: Vec<String> = Vec::new();
    let mut mapa: HashMap<String, usize> = HashMap::new();
    for (arquivo, paginas) in itens {
        // basename que aceita \ e / (o CSV do Windows pode ser lido em qualquer lugar)
        let nome = arquivo
            .rsplit(['\\', '/'])
            .next()
            .unwrap_or("")
            .trim()
            .to_owned();
        if nome.is_empty() {
            continue;
        }
        if paginas == 0 {
            mapa.remove(&nome);
            ordem.retain(|n| n != &nome);
            continue;
        }
        if mapa.insert(nome.clone(), paginas).is_none() {
            ordem.push(nome);
        }
    }
    let mut linhas: Vec<_> = ordem
        .into_iter()
        .map(|n| {
            let p = mapa[&n];
            (n, p)
        })
        .collect();
    linhas.sort_by_key(|(n, _)| n.to_lowercase());
    linhas
}

fn planilha(linhas: &[(String, usize)]) -> Result<Vec<u8>> {
    let mut wb = Workbook::new();
    let ws = wb.add_worksheet();
    ws.set_name("Arquivos")?;
    let cab = Format::new()
        .set_bold()
        .set_font_color(Color::White)
        .set_background_color(Color::RGB(0x1B4F9C))
        .set_align(FormatAlign::Center)
        .set_align(FormatAlign::VerticalCenter);
    ws.write_string_with_format(0, 0, "nome_arquivo", &cab)?;
    ws.write_string_with_format(0, 1, "qtd_paginas", &cab)?;
    for (i, (nome, paginas)) in linhas.iter().enumerate() {
        let r = i as u32 + 1;
        ws.write_string(r, 0, nome)?;
        ws.write_number(r, 1, *paginas as f64)?;
    }
    ws.set_row_height(0, 20)?;
    if !linhas.is_empty() {
        let colunas = [
            TableColumn::new()
                .set_header("nome_arquivo")
                .set_header_format(&cab),
            TableColumn::new()
                .set_header("qtd_paginas")
                .set_header_format(&cab),
        ];
        let tabela = Table::new()
            .set_name("TabelaArquivos")
            .set_style(TableStyle::Medium9)
            .set_banded_rows(true)
            .set_columns(&colunas);
        ws.add_table(0, 0, linhas.len() as u32, 1, &tabela)?;
    }
    let maior = linhas
        .iter()
        .map(|(n, _)| n.chars().count())
        .max()
        .unwrap_or(20);
    ws.set_column_width(0, (maior + 4).clamp(30, 80) as f64)?;
    ws.set_column_width(1, 18)?;
    ws.set_freeze_panes(1, 0)?;
    Ok(wb.save_to_buffer()?)
}

/// Se o xlsx estiver aberto no Excel (gravação recusada), salva como
/// `nome_AAAAmmdd_HHMMSS.xlsx`; se também falhar, pede para fechar o arquivo.
fn salvar_com_fallback(destino: &Path, bytes: &[u8]) -> Result<PathBuf> {
    if fs::write(destino, bytes).is_ok() {
        return Ok(destino.to_path_buf());
    }
    let sufixo = chrono::Local::now().format("%Y%m%d_%H%M%S");
    let stem = destino.file_stem().unwrap_or_default().to_string_lossy();
    let ext = destino
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    let alternativo = destino.with_file_name(format!("{stem}_{sufixo}{ext}"));
    if fs::write(&alternativo, bytes).is_ok() {
        return Ok(alternativo);
    }
    bail!(
        "Não foi possível salvar o Excel. Feche o arquivo '{}' se ele estiver aberto e tente novamente.",
        destino.file_name().unwrap_or_default().to_string_lossy()
    )
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn tempo_como_round_do_python() {
        assert_eq!(tempo_python(2.0), "2.0");
        assert_eq!(tempo_python(0.3456), "0.35");
        assert_eq!(tempo_python(12.299), "12.3");
        assert_eq!(tempo_python(0.0), "0.0");
    }

    #[test]
    fn csv_escreve_e_le_de_volta() {
        let l = linha_csv(&["a", "b,c", "d\"e", "f\ng", ""]);
        assert_eq!(l, "a,\"b,c\",\"d\"\"e\",\"f\ng\",\r\n");
        let lido = ler_csv(&format!("x,y\r\n{l}"));
        assert_eq!(lido, [vec!["x", "y"], vec!["a", "b,c", "d\"e", "f\ng", ""]]);
    }

    #[test]
    fn itens_sem_duplicados_e_sem_zero() {
        let itens = vec![
            (r"C:\E\b.pdf".into(), 3),
            ("/x/A.pdf".into(), 2),
            (r"C:\E\sub\b.pdf".into(), 5),
            ("c.pdf".into(), 4),
            ("c.pdf".into(), 0),
            ("".into(), 9),
        ];
        assert_eq!(
            normalizar_itens(itens),
            [("A.pdf".into(), 2), ("b.pdf".into(), 5)]
        );
    }

    #[test]
    fn relatorio_csv_e_excel() {
        let d = std::env::temp_dir().join(format!("ocrpdfa-rel-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        let rel = Relatorio::new(
            &d.join("Relatorios/relatorio.csv"),
            &d.join("Relatorios/relatorio_paginas.xlsx"),
        )
        .unwrap();
        let movido = d.join("Backup/um.pdf");
        fs::create_dir_all(movido.parent().unwrap()).unwrap();
        fs::write(&movido, b"x").unwrap();
        rel.adicionar(&d.join("Entrada/um.pdf"), "OK", 1.234, "", &movido)
            .unwrap();
        rel.adicionar(
            &d.join("Entrada/dois, com virgula.pdf"),
            "ERRO",
            0.5,
            "falhou: \"x\"",
            Path::new("s.pdf"),
        )
        .unwrap();
        let texto = fs::read_to_string(&rel.csv).unwrap();
        let linhas = ler_csv(&texto);
        assert_eq!(linhas[0], CABECALHO);
        assert_eq!(linhas[1][2..4], ["OK", "1.23"]);
        assert_eq!(
            linhas[2][1],
            d.join("Entrada/dois, com virgula.pdf").to_string_lossy()
        );
        assert_eq!(linhas[2][4], "falhou: \"x\"");
        // de novo não duplica o cabeçalho
        let rel = Relatorio::new(&rel.csv, &rel.xlsx).unwrap();

        // só o "um.pdf" tem páginas (o original foi movido; conta pelo destino)
        let contar = |p: &Path| if p == movido { 7 } else { 0 };
        let salvo = rel.exportar_excel(&contar).unwrap();
        assert_eq!(salvo, rel.xlsx);
        let bytes = fs::read(&salvo).unwrap();
        assert_eq!(&bytes[..2], b"PK");
        fs::remove_dir_all(&d).unwrap();
    }
}
