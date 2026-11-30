//! Núcleo do OCR PDFA v2 (sem GUI).

pub mod bibliotecas;
pub mod config;
pub mod diagnostico;
pub mod estado;
pub mod execucao;
pub mod fileops;
pub mod log;
pub mod lote;
pub mod ocr;
pub mod paralelo;
pub mod pdfa;
pub mod pipeline;
pub mod relatorio;
pub mod render;
pub mod retomada;
pub mod scan;
pub mod sistema;
pub mod textlayer;

use config::{Modelo, Modo};

/// `por.traineddata` do tessdata_best (mais preciso, mais lento). Origem e hash em BUILD.md.
pub static MODELO_BEST: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../assets/por_best.traineddata"
));

/// `por.traineddata` do tessdata_fast (mais rápido e leve, um pouco menos preciso).
pub static MODELO_FAST: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../assets/por_fast.traineddata"
));

/// PaddleOCR PP-OCRv6 small (Apache-2.0), modo Máximo: detecção de linhas.
pub static MODELO_PADDLE_DET: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../assets/ppocrv6_det_small.onnx"
));

/// PaddleOCR PP-OCRv6 small, reconhecimento (multilíngue, inclui português; o
/// dicionário vai dentro do modelo).
pub static MODELO_PADDLE_REC: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../assets/ppocrv6_rec_small.onnx"
));

/// Qual OCR o modo usa.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Motor {
    Tesseract,
    /// PaddleOCR, com o Tesseract best de reserva por página.
    Paddle,
}

/// O que cada modo usa no OCR local.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Perfil {
    pub motor: Motor,
    /// Modelo do Tesseract (no Paddle, o da reserva).
    pub modelo: &'static [u8],
    /// "best", "fast" ou "PaddleOCR", para logs e relatórios.
    pub nome_modelo: &'static str,
    pub dpi: u32,
}

/// Leve: Tesseract fast a 200 dpi. Normal: Tesseract best a 300 dpi.
/// Máximo: PaddleOCR a 300 dpi (a detecção trabalha com no máximo 2000 px, então
/// 400 dpi só deixava a renderização mais lenta; ver docs/benchmark.md).
/// `Modelo=Best|Fast` no config.ini força o Tesseract com esse modelo, mantendo o
/// dpi do modo.
pub fn perfil(modo: Modo, modelo: Modelo) -> Perfil {
    let dpi = match modo {
        Modo::Leve => 200,
        Modo::Normal | Modo::Maximo => 300,
    };
    let tesseract = |best: bool| Perfil {
        motor: Motor::Tesseract,
        modelo: if best { MODELO_BEST } else { MODELO_FAST },
        nome_modelo: if best { "best" } else { "fast" },
        dpi,
    };
    match (modo, modelo) {
        (_, Modelo::Best) => tesseract(true),
        (_, Modelo::Fast) => tesseract(false),
        (Modo::Leve, Modelo::Auto) => tesseract(false),
        (Modo::Normal, Modelo::Auto) => tesseract(true),
        (Modo::Maximo, Modelo::Auto) => Perfil {
            motor: Motor::Paddle,
            modelo: MODELO_BEST,
            nome_modelo: "PaddleOCR",
            dpi,
        },
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn perfis_por_modo_e_modelo() {
        assert_eq!(perfil(Modo::Leve, Modelo::Auto).nome_modelo, "fast");
        assert_eq!(perfil(Modo::Leve, Modelo::Auto).dpi, 200);
        assert_eq!(perfil(Modo::Normal, Modelo::Auto).nome_modelo, "best");
        let m = perfil(Modo::Maximo, Modelo::Auto);
        assert_eq!(
            (m.motor, m.dpi, m.modelo),
            (Motor::Paddle, 300, MODELO_BEST)
        );
        assert_eq!(perfil(Modo::Maximo, Modelo::Best).motor, Motor::Tesseract);
        let p = perfil(Modo::Normal, Modelo::Fast);
        assert_eq!((p.nome_modelo, p.dpi), ("fast", 300));
        assert_eq!(perfil(Modo::Leve, Modelo::Best).nome_modelo, "best");
        assert_ne!(MODELO_BEST.len(), MODELO_FAST.len());
    }
}
