use std::path::Path;                              // caminho de pasta/arquivo

use anyhow::{Context, Result, ensure};            // ensure! = "se a condição for falsa, devolve erro"
use pdfium_render::prelude::*;                    // tipos do pdfium-render (Pdfium, PdfPage, PdfRenderConfig…)

use crate::ocr::Imagem;                           // nossa struct de imagem em memória

pub fn carregar_pdfium(pasta: &Path) -> Result<Pdfium> {
    let caminho = Pdfium::pdfium_platform_library_name_at_path(pasta); // monta "<pasta>\pdfium.dll"
    let bindings = Pdfium::bind_to_library(&caminho)                  // carrega a DLL
        .with_context(|| format!("não consegui carregar {}", caminho.display()))?;
    Ok(Pdfium::new(bindings))                     // inicializa o pdfium e devolve
}

pub fn pagina_tem_texto(pagina: &PdfPage) -> Result<bool> {
    Ok(!pagina.text()?.all().trim().is_empty())   // extrai todo o texto; se sobrar algo além de espaços, tem texto
}

pub fn renderizar_cinza(pagina: &PdfPage, dpi: u32) -> Result<Imagem> {
    ensure!(dpi > 0, "dpi inválido");             // dpi 0 não faz sentido
    let config = PdfRenderConfig::new()
        .scale_page_by_factor(dpi as f32 / 72.0)  // PDF mede em pontos (72 por polegada) → escala para o dpi
        .set_format(PdfBitmapFormat::BGRx);       // 4 bytes por pixel (azul, verde, vermelho, sobra)
                                                  // (renderizar direto em cinza saiu branco no teste)
    let bitmap = pagina.render_with_config(&config)?; // o pdfium desenha a página
    let largura = u32::try_from(bitmap.width())?; // largura em pixels
    let altura = u32::try_from(bitmap.height())?; // altura em pixels
    let bgrx = bitmap.as_raw_bytes();             // copia os bytes da imagem
    drop(bitmap);                                 // libera a memória do pdfium já
    ensure!(largura > 0 && altura > 0 && !bgrx.is_empty(), "bitmap vazio");
    let stride = bgrx.len() / altura as usize;    // bytes por linha (o pdfium pode pôr enchimento no fim)
    let dados = bgrx_para_cinza(&bgrx, largura as usize, altura as usize, stride)?; // converte para cinza
    Ok(Imagem { dados, largura, altura, bytes_por_pixel: 1, bytes_por_linha: largura, dpi }) // 1 byte/pixel
}

fn bgrx_para_cinza(bgrx: &[u8], largura: usize, altura: usize, stride: usize) -> Result<Vec<u8>> {
    ensure!(stride >= largura * 4, "stride menor que a largura");      // cada linha precisa caber
    ensure!(bgrx.len() >= stride * altura, "buffer menor que altura × stride"); // o buffer precisa ter todas as linhas
    let mut cinza = Vec::with_capacity(largura * altura);              // reserva 1 byte por pixel
    for linha in bgrx.chunks_exact(stride).take(altura) {              // percorre linha por linha
        cinza.extend(linha[..largura * 4].chunks_exact(4).map(|px| {   // pega cada pixel (4 bytes), sem o enchimento
            let (b, g, r) = (px[0] as u32, px[1] as u32, px[2] as u32);// separa azul, verde, vermelho
            ((299 * r + 587 * g + 114 * b + 500) / 1000) as u8         // fórmula de luminância (a mesma da Leptonica)
        }));
    }
    Ok(cinza)                                                          // imagem cinza, sem enchimento
}
