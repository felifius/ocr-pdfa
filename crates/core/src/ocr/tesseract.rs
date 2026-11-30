//! Tesseract como biblioteca, pela API C (`tesseract/capi.h`).
//!
//! Binding escrito à mão só com as funções usadas, conferidas no `capi.h` da
//! 5.5.x. Evita o bindgen (que exigiria LLVM/libclang na máquina de build).

use std::ffi::{CStr, CString, c_char, c_float, c_int};
use std::ptr;

use anyhow::{Result, bail, ensure};

use super::{Imagem, OcrEngine, Palavra};

mod ffi {
    use std::ffi::{c_char, c_float, c_int};

    #[repr(C)]
    pub struct TessBaseAPI {
        _priv: [u8; 0],
    }
    #[repr(C)]
    pub struct TessResultIterator {
        _priv: [u8; 0],
    }
    #[repr(C)]
    pub struct TessPageIterator {
        _priv: [u8; 0],
    }

    // Valores dos enums de capi.h (enums C têm tamanho de int no MSVC e no gcc).
    pub const OEM_LSTM_ONLY: c_int = 1;
    pub const PSM_AUTO: c_int = 3;
    pub const RIL_WORD: c_int = 3;
    /// Leptonica (environ.h): L_SEVERITY_NONE, não imprime nenhuma mensagem.
    pub const L_SEVERITY_NONE: c_int = 6;

    unsafe extern "C" {
        pub fn TessVersion() -> *const c_char;
        pub fn TessDeleteText(text: *const c_char);

        pub fn TessBaseAPICreate() -> *mut TessBaseAPI;
        pub fn TessBaseAPIDelete(handle: *mut TessBaseAPI);
        pub fn TessBaseAPIInit5(
            handle: *mut TessBaseAPI,
            data: *const c_char,
            data_size: c_int,
            language: *const c_char,
            mode: c_int,
            configs: *mut *mut c_char,
            configs_size: c_int,
            vars_vec: *mut *mut c_char,
            vars_values: *mut *mut c_char,
            vars_vec_size: usize,
            set_only_non_debug_params: c_int,
        ) -> c_int;
        pub fn TessBaseAPISetPageSegMode(handle: *mut TessBaseAPI, mode: c_int);
        pub fn TessBaseAPISetVariable(
            handle: *mut TessBaseAPI,
            name: *const c_char,
            value: *const c_char,
        ) -> c_int;
        pub fn TessBaseAPISetImage(
            handle: *mut TessBaseAPI,
            imagedata: *const u8,
            width: c_int,
            height: c_int,
            bytes_per_pixel: c_int,
            bytes_per_line: c_int,
        );
        pub fn TessBaseAPISetSourceResolution(handle: *mut TessBaseAPI, ppi: c_int);
        pub fn TessBaseAPIRecognize(
            handle: *mut TessBaseAPI,
            monitor: *mut std::ffi::c_void,
        ) -> c_int;
        pub fn TessBaseAPIGetIterator(handle: *mut TessBaseAPI) -> *mut TessResultIterator;
        pub fn TessBaseAPIClear(handle: *mut TessBaseAPI);

        pub fn TessResultIteratorDelete(handle: *mut TessResultIterator);
        pub fn TessResultIteratorGetPageIterator(
            handle: *mut TessResultIterator,
        ) -> *mut TessPageIterator;
        pub fn TessResultIteratorNext(handle: *mut TessResultIterator, level: c_int) -> c_int;
        pub fn TessResultIteratorGetUTF8Text(
            handle: *const TessResultIterator,
            level: c_int,
        ) -> *mut c_char;
        pub fn TessResultIteratorConfidence(
            handle: *const TessResultIterator,
            level: c_int,
        ) -> c_float;
        pub fn TessPageIteratorBoundingBox(
            handle: *const TessPageIterator,
            level: c_int,
            left: *mut c_int,
            top: *mut c_int,
            right: *mut c_int,
            bottom: *mut c_int,
        ) -> c_int;
    }

    unsafe extern "C" {
        /// Leptonica: nível mínimo das mensagens que ela escreve no stderr.
        pub fn setMsgSeverity(newsev: c_int) -> c_int;
    }
}

/// Versão do Tesseract linkado (ex.: "5.5.1").
pub fn versao() -> String {
    // SAFETY: TessVersion devolve uma string estática terminada em NUL.
    unsafe { CStr::from_ptr(ffi::TessVersion()) }
        .to_string_lossy()
        .into_owned()
}

/// Um `TessBaseAPI` com o modelo já carregado. Não é `Sync`: uma instância por worker.
pub struct Tesseract {
    handle: *mut ffi::TessBaseAPI,
    idioma: String,
}

// SAFETY: o TessBaseAPI pode mudar de thread, desde que só uma o use por vez
// (garantido por &mut self e pela ausência de Sync).
unsafe impl Send for Tesseract {}

impl Tesseract {
    /// Carrega o modelo a partir da memória (`TessBaseAPIInit5`), LSTM, PSM 3.
    pub fn new(modelo: &[u8], idioma: &str) -> Result<Self> {
        // data_size == 0 faria o Tesseract interpretar `data` como caminho de pasta.
        ensure!(!modelo.is_empty(), "modelo do Tesseract vazio");
        let tamanho = c_int::try_from(modelo.len())?;
        let lang = CString::new(idioma)?;

        // SAFETY: handle novo; o Tesseract copia o buffer do modelo (LoadMemBuffer).
        unsafe {
            let handle = ffi::TessBaseAPICreate();
            ensure!(!handle.is_null(), "TessBaseAPICreate falhou");
            let rc = ffi::TessBaseAPIInit5(
                handle,
                modelo.as_ptr().cast::<c_char>(),
                tamanho,
                lang.as_ptr(),
                ffi::OEM_LSTM_ONLY,
                ptr::null_mut(),
                0,
                ptr::null_mut(),
                ptr::null_mut(),
                0,
                0,
            );
            if rc != 0 {
                ffi::TessBaseAPIDelete(handle);
                bail!("TessBaseAPIInit5 falhou (código {rc}) para o idioma '{idioma}'");
            }
            ffi::TessBaseAPISetPageSegMode(handle, ffi::PSM_AUTO);
            silenciar(handle);
            Ok(Self {
                handle,
                idioma: idioma.to_owned(),
            })
        }
    }
}

impl OcrEngine for Tesseract {
    fn reconhecer(&mut self, img: &Imagem, idioma: &str) -> Result<Vec<Palavra>> {
        ensure!(
            idioma == self.idioma,
            "motor carregado com '{}', pedido '{idioma}'",
            self.idioma
        );
        validar(img)?;
        // SAFETY: `img` foi validada (buffer cobre altura × bytes_por_linha) e vive
        // até o fim desta função; TessBaseAPIClear solta a referência à imagem.
        unsafe {
            ffi::TessBaseAPISetImage(
                self.handle,
                img.dados.as_ptr(),
                img.largura as c_int,
                img.altura as c_int,
                img.bytes_por_pixel as c_int,
                img.bytes_por_linha as c_int,
            );
            ffi::TessBaseAPISetSourceResolution(self.handle, img.dpi as c_int);

            let resultado = if ffi::TessBaseAPIRecognize(self.handle, ptr::null_mut()) != 0 {
                Err(anyhow::anyhow!("TessBaseAPIRecognize falhou"))
            } else {
                Ok(extrair_palavras(self.handle))
            };
            // Libera imagem e resultados; mantém o modelo carregado.
            ffi::TessBaseAPIClear(self.handle);
            resultado
        }
    }
}

impl Drop for Tesseract {
    fn drop(&mut self) {
        // SAFETY: handle criado em new() e não usado depois daqui.
        unsafe { ffi::TessBaseAPIDelete(self.handle) }
    }
}

/// Cala os avisos internos que iriam para o console ("Error in boxClipToRectangle",
/// "Detected N diacritics"). Não escondem falhas: essas voltam como código de erro.
unsafe fn silenciar(handle: *mut ffi::TessBaseAPI) {
    let nulo: &CStr = if cfg!(windows) { c"NUL" } else { c"/dev/null" };
    // SAFETY: handle válido; strings estáticas terminadas em NUL.
    unsafe {
        ffi::setMsgSeverity(ffi::L_SEVERITY_NONE);
        ffi::TessBaseAPISetVariable(handle, c"debug_file".as_ptr(), nulo.as_ptr());
    }
}

fn validar(img: &Imagem) -> Result<()> {
    ensure!(
        matches!(img.bytes_por_pixel, 1 | 3 | 4),
        "bytes_por_pixel inválido: {}",
        img.bytes_por_pixel
    );
    ensure!(img.largura > 0 && img.altura > 0, "imagem vazia");
    ensure!(
        img.bytes_por_linha as u64 >= img.largura as u64 * img.bytes_por_pixel as u64,
        "bytes_por_linha menor que a largura"
    );
    ensure!(
        img.dados.len() as u64 >= img.bytes_por_linha as u64 * img.altura as u64,
        "buffer menor que altura × bytes_por_linha"
    );
    ensure!(
        img.bytes_por_linha <= i32::MAX as u32 && img.altura <= i32::MAX as u32,
        "imagem grande demais"
    );
    ensure!(img.dpi > 0, "dpi inválido");
    Ok(())
}

/// Percorre o resultado no nível WORD. Descarta confiança < 0 e palavras vazias.
unsafe fn extrair_palavras(handle: *mut ffi::TessBaseAPI) -> Vec<Palavra> {
    let mut palavras = Vec::new();
    // SAFETY: chamada logo após um Recognize bem-sucedido; o iterador é liberado no fim.
    unsafe {
        let it = ffi::TessBaseAPIGetIterator(handle);
        if it.is_null() {
            return palavras; // página sem nenhum texto
        }
        let pit = ffi::TessResultIteratorGetPageIterator(it);
        loop {
            let txt = ffi::TessResultIteratorGetUTF8Text(it, ffi::RIL_WORD);
            if !txt.is_null() {
                let texto = CStr::from_ptr(txt).to_string_lossy().trim().to_owned();
                ffi::TessDeleteText(txt);
                let confianca: c_float = ffi::TessResultIteratorConfidence(it, ffi::RIL_WORD);
                let (mut l, mut t, mut r, mut b) = (0, 0, 0, 0);
                let tem_bbox = ffi::TessPageIteratorBoundingBox(
                    pit,
                    ffi::RIL_WORD,
                    &mut l,
                    &mut t,
                    &mut r,
                    &mut b,
                ) != 0;
                if tem_bbox && confianca >= 0.0 && !texto.is_empty() {
                    palavras.push(Palavra {
                        texto,
                        bbox: [l as f32, t as f32, r as f32, b as f32],
                        confianca,
                    });
                }
            }
            if ffi::TessResultIteratorNext(it, ffi::RIL_WORD) == 0 {
                break;
            }
        }
        ffi::TessResultIteratorDelete(it);
    }
    palavras
}

#[cfg(test)]
mod testes {
    use super::*;

    fn img(largura: u32, altura: u32, bpp: u32, linha: u32, len: usize) -> Imagem {
        Imagem {
            dados: vec![255; len],
            largura,
            altura,
            bytes_por_pixel: bpp,
            bytes_por_linha: linha,
            dpi: 300,
        }
    }

    #[test]
    fn validar_aceita_stride_com_padding() {
        assert!(validar(&img(10, 2, 1, 12, 24)).is_ok());
    }

    #[test]
    fn validar_rejeita_buffer_curto_e_bpp_invalido() {
        assert!(validar(&img(10, 2, 1, 12, 23)).is_err());
        assert!(validar(&img(10, 2, 1, 9, 100)).is_err());
        assert!(validar(&img(10, 2, 2, 20, 100)).is_err());
        assert!(validar(&img(0, 2, 1, 0, 0)).is_err());
    }

    #[test]
    fn modelo_vazio_e_rejeitado() {
        assert!(Tesseract::new(&[], "por").is_err());
    }

    #[test]
    fn carrega_modelos_embutidos_e_le_pagina_em_branco() {
        for modelo in [crate::MODELO_BEST, crate::MODELO_FAST] {
            let mut t = Tesseract::new(modelo, "por").expect("modelo embutido deve carregar");
            let branca = img(200, 100, 1, 200, 200 * 100);
            assert!(t.reconhecer(&branca, "por").unwrap().is_empty());
            assert!(t.reconhecer(&branca, "eng").is_err());
        }
    }
}
