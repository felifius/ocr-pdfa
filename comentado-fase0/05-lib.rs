pub mod ocr;                                        // módulo do OCR (pasta src/ocr)
pub mod render;                                     // módulo do pdfium (src/render.rs)

pub static MODELO_POR: &[u8] =                      // um bloco de bytes fixo dentro do executável
    include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/por.traineddata")); // copia o arquivo inteiro na compilação
