//! Ferramenta de benchmark: OCR de imagens PGM (P5) com um motor e texto na saída.
//! Uso: ocr_imagem <tess-best|tess-fast|paddle> <pasta-do-onnxruntime> <saida-dir> <img.pgm>...

use std::path::Path;
use std::time::Instant;

use anyhow::{Context, Result, bail};
use ocr_pdfa_core::ocr::paddle::{self, Paddle};
use ocr_pdfa_core::ocr::tesseract::Tesseract;
use ocr_pdfa_core::ocr::{Imagem, OcrEngine};
use ocr_pdfa_core::{MODELO_BEST, MODELO_FAST, MODELO_PADDLE_DET, MODELO_PADDLE_REC};

fn ler_pgm(p: &Path) -> Result<Imagem> {
    let b = std::fs::read(p)?;
    let mut campos = Vec::new();
    let mut i = 0;
    while campos.len() < 4 {
        while b[i].is_ascii_whitespace() {
            i += 1;
        }
        let ini = i;
        while !b[i].is_ascii_whitespace() {
            i += 1;
        }
        campos.push(String::from_utf8_lossy(&b[ini..i]).to_string());
    }
    if campos[0] != "P5" {
        bail!("só PGM P5");
    }
    let (w, h): (u32, u32) = (campos[1].parse()?, campos[2].parse()?);
    let dados = b[i + 1..].to_vec();
    Ok(Imagem {
        dados,
        largura: w,
        altura: h,
        bytes_por_pixel: 1,
        bytes_por_linha: w,
        dpi: 300,
    })
}

fn main() -> Result<()> {
    let a: Vec<String> = std::env::args().collect();
    let (motor, ort_dir, saida) = (a[1].as_str(), Path::new(&a[2]), Path::new(&a[3]));
    std::fs::create_dir_all(saida)?;
    let mut paddle_m = None;
    let mut tess = None;
    let t0 = Instant::now();
    match motor {
        "paddle" => paddle_m = Some(Paddle::new(ort_dir, MODELO_PADDLE_DET, MODELO_PADDLE_REC)?),
        "tess-best" => tess = Some(Tesseract::new(MODELO_BEST, "por")?),
        "tess-fast" => tess = Some(Tesseract::new(MODELO_FAST, "por")?),
        _ => bail!("motor?"),
    }
    eprintln!("carregou em {} ms", t0.elapsed().as_millis());
    for img_p in &a[4..] {
        let img = ler_pgm(Path::new(img_p)).with_context(|| img_p.clone())?;
        let t = Instant::now();
        let texto = if let Some(p) = paddle_m.as_mut() {
            let linhas = p.linhas(&img)?;
            let conf = paddle::confianca_da_pagina(&linhas).unwrap_or(0.0);
            eprintln!("{img_p}: confiança {conf:.3}, {} linhas", linhas.len());
            let ok = paddle::so_confiaveis(linhas);
            agrupar(&ok)
        } else {
            let pal = tess.as_mut().unwrap().reconhecer(&img, "por")?;
            agrupar(&pal)
        };
        let nome = Path::new(img_p)
            .file_stem()
            .unwrap()
            .to_string_lossy()
            .to_string();
        std::fs::write(saida.join(format!("{nome}.txt")), texto)?;
        println!("{nome}\t{:.2}", t.elapsed().as_secs_f64());
    }
    Ok(())
}

/// Palavras em linhas: quebra quando a próxima começa à esquerda da anterior.
fn agrupar(p: &[ocr_pdfa_core::ocr::Palavra]) -> String {
    let mut s = String::new();
    let mut ult_x = f32::MIN;
    for w in p {
        if w.bbox[0] < ult_x {
            s.push('\n');
        } else if !s.is_empty() {
            s.push(' ');
        }
        s.push_str(&w.texto);
        ult_x = w.bbox[0];
    }
    s
}
