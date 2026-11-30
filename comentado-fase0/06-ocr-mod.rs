pub mod tesseract;                  // o motor Tesseract fica em ocr/tesseract.rs

use anyhow::Result;                 // Result = "deu certo ou deu erro"

pub struct Imagem {                 // uma imagem em memória, como sai do pdfium
    pub dados: Vec<u8>,             // os pixels, linha após linha
    pub largura: u32,               // largura em pixels
    pub altura: u32,                // altura em pixels
    pub bytes_por_pixel: u32,       // 1 = cinza, 3 = RGB, 4 = RGBA
    pub bytes_por_linha: u32,       // bytes de cada linha (pode ser maior que largura × bytes_por_pixel)
    pub dpi: u32,                   // resolução usada na renderização (300 no modo Normal)
}

#[derive(Debug, Clone, PartialEq)]  // permite imprimir, copiar e comparar (útil nos testes)
pub struct Palavra {                // uma palavra reconhecida pelo OCR
    pub texto: String,              // o texto, com acentos
    pub bbox: [f32; 4],             // caixa em pixels: [esquerda, topo, direita, base]
    pub confianca: f32,             // confiança de 0 a 100
}

pub trait OcrEngine: Send {         // o que todo motor de OCR precisa saber fazer (Send = pode ir para outra thread)
    fn reconhecer(&mut self, img: &Imagem, idioma: &str) -> Result<Vec<Palavra>>; // recebe a imagem, devolve as palavras
}
