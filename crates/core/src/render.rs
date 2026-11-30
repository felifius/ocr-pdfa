//! pdfium: detectar texto na página e renderizar em memória (escala de cinza).

use std::path::Path;

use anyhow::{Context, Result, ensure};
use pdfium_render::prelude::*;

use crate::ocr::Imagem;

/// Mensagem legível para quem lê o relatório (o Debug do pdfium-render é técnico).
pub fn explicar_erro(e: &PdfiumError) -> String {
    use PdfiumInternalError as I;
    match e {
        PdfiumError::PdfiumLibraryInternalError(I::FormatError) => {
            "o arquivo não é um PDF válido ou está corrompido".into()
        }
        PdfiumError::PdfiumLibraryInternalError(I::PasswordError) => {
            "o PDF é protegido por senha".into()
        }
        PdfiumError::PdfiumLibraryInternalError(I::SecurityError) => {
            "o PDF usa uma proteção não suportada".into()
        }
        PdfiumError::PdfiumLibraryInternalError(I::FileError) => {
            "não foi possível ler o arquivo".into()
        }
        outro => format!("pdfium não abriu o PDF: {outro:?}"),
    }
}

/// Carrega o `pdfium.dll` (ou `libpdfium.so`) da pasta indicada.
/// Só pode ser chamado uma vez por processo (limitação do pdfium-render).
pub fn carregar_pdfium(pasta: &Path) -> Result<Pdfium> {
    let caminho = Pdfium::pdfium_platform_library_name_at_path(pasta);
    let bindings = Pdfium::bind_to_library(&caminho)
        .with_context(|| format!("não consegui carregar {}", caminho.display()))?;
    Ok(Pdfium::new(bindings))
}

/// A página já tem texto extraível? (equivalente ao --skip-text e ao
/// `get_text().strip()` do Python).
///
/// Percorre os caracteres em vez de usar `PdfPageText::all()`: o `all()` recorta pelo
/// retângulo [0, 0, largura, altura], que não cobre páginas com /Rotate 90/270 nem
/// MediaBox fora da origem (o texto ficaria invisível e a página iria para o OCR à toa).
pub fn pagina_tem_texto(pagina: &PdfPage) -> Result<bool> {
    Ok(texto_completo(pagina)?.chars().any(|c| !c.is_whitespace()))
}

/// Todo o texto da página, na ordem do arquivo, sem recorte por retângulo.
pub fn texto_completo(pagina: &PdfPage) -> Result<String> {
    Ok(pagina
        .text()?
        .chars()
        .iter()
        .filter_map(|c| c.unicode_char())
        .collect())
}

/// Renderiza a página no dpi pedido e devolve 8 bits de cinza, sem padding.
///
/// Renderiza em BGRx e converte aqui: no teste com o pdfium chromium/8125, renderizar
/// direto em `PdfBitmapFormat::Gray` devolveu a página toda branca (imagens não
/// desenhadas). O buffer BGRx é solto antes do OCR, então o pico de RAM durante o
/// OCR é só o do cinza (1/4).
pub fn renderizar_cinza(pagina: &PdfPage, dpi: u32) -> Result<Imagem> {
    ensure!(dpi > 0, "dpi inválido");
    let config = PdfRenderConfig::new()
        .scale_page_by_factor(dpi as f32 / 72.0)
        .set_format(PdfBitmapFormat::BGRx);
    let bitmap = pagina.render_with_config(&config)?;
    let largura = u32::try_from(bitmap.width())?;
    let altura = u32::try_from(bitmap.height())?;
    let bgrx = bitmap.as_raw_bytes();
    drop(bitmap);
    ensure!(
        largura > 0 && altura > 0 && !bgrx.is_empty(),
        "bitmap vazio"
    );
    // O pdfium alinha as linhas; o mesmo cálculo que o pdfium-render usa em as_rgba_bytes().
    let stride = bgrx.len() / altura as usize;
    let dados = bgrx_para_cinza(&bgrx, largura as usize, altura as usize, stride)?;
    Ok(Imagem {
        dados,
        largura,
        altura,
        bytes_por_pixel: 1,
        bytes_por_linha: largura,
        dpi,
    })
}

/// Luminância Rec. 601 em inteiros (mesmos pesos da Leptonica), determinística.
fn bgrx_para_cinza(bgrx: &[u8], largura: usize, altura: usize, stride: usize) -> Result<Vec<u8>> {
    ensure!(stride >= largura * 4, "stride menor que a largura");
    ensure!(
        bgrx.len() >= stride * altura,
        "buffer menor que altura × stride"
    );
    let mut cinza = Vec::with_capacity(largura * altura);
    for linha in bgrx.chunks_exact(stride).take(altura) {
        cinza.extend(linha[..largura * 4].chunks_exact(4).map(|px| {
            let (b, g, r) = (px[0] as u32, px[1] as u32, px[2] as u32);
            ((299 * r + 587 * g + 114 * b + 500) / 1000) as u8
        }));
    }
    Ok(cinza)
}

#[cfg(test)]
mod testes {
    use super::bgrx_para_cinza;

    #[test]
    fn converte_bgrx_respeitando_stride() {
        // 2x2 px, stride 12 (4 bytes de padding por linha)
        #[rustfmt::skip]
        let bgrx = [
            0, 0, 0, 0,      255, 255, 255, 0,  9, 9, 9, 9,
            0, 0, 255, 0,    255, 0, 0, 0,      9, 9, 9, 9,
        ];
        let cinza = bgrx_para_cinza(&bgrx, 2, 2, 12).unwrap();
        assert_eq!(cinza, vec![0, 255, 76, 29]); // preto, branco, vermelho, azul
    }

    #[test]
    fn rejeita_buffer_curto() {
        assert!(bgrx_para_cinza(&[0; 15], 2, 2, 8).is_err());
        assert!(bgrx_para_cinza(&[0; 16], 3, 2, 8).is_err());
    }
}
