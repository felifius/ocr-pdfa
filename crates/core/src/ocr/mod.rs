pub mod paddle;
pub mod tesseract;

use anyhow::Result;

/// Bitmap em memória, como sai do pdfium. `bytes_por_linha` pode ser maior que
/// `largura * bytes_por_pixel` (alinhamento do pdfium).
pub struct Imagem {
    pub dados: Vec<u8>,
    pub largura: u32,
    pub altura: u32,
    /// 1 = cinza, 3 = RGB, 4 = RGBA.
    pub bytes_por_pixel: u32,
    pub bytes_por_linha: u32,
    pub dpi: u32,
}

/// Palavra reconhecida. `bbox` = [esquerda, topo, direita, base] em pixels da imagem.
#[derive(Debug, Clone, PartialEq)]
pub struct Palavra {
    pub texto: String,
    pub bbox: [f32; 4],
    pub confianca: f32,
}

/// Uma instância por worker: o modelo é carregado uma vez e reutilizado.
pub trait OcrEngine: Send {
    fn reconhecer(&mut self, img: &Imagem, idioma: &str) -> Result<Vec<Palavra>>;

    /// Observação sobre a última página (ex.: refeita com outro motor), para o log.
    fn aviso(&mut self) -> Option<String> {
        None
    }
}
