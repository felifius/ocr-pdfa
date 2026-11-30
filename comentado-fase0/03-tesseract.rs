use std::ffi::{CStr, CString, c_char, c_float, c_int}; // tipos para conversar com C (texto C, int C, float C)
use std::ptr;                                      // ponteiro nulo (null) para parâmetros que não usamos

use anyhow::{Result, bail, ensure};                // Result = ok/erro; bail! = devolve erro; ensure! = confere condição

use super::{Imagem, OcrEngine, Palavra};           // tipos definidos em ocr/mod.rs

mod ffi {                                          // "foreign function interface": tudo que vem do C
    use std::ffi::{c_char, c_float, c_int};        // tipos C dentro deste módulo

    #[repr(C)]                                     // mesmo layout de memória que o C
    pub struct TessBaseAPI {                       // a instância do Tesseract (opaca: só usamos ponteiro)
        _priv: [u8; 0],                            // tamanho zero: o Rust nunca olha dentro
    }
    #[repr(C)]
    pub struct TessResultIterator {                // iterador sobre o resultado do OCR (opaco)
        _priv: [u8; 0],
    }
    #[repr(C)]
    pub struct TessPageIterator {                  // iterador de layout, usado para pegar as caixas (opaco)
        _priv: [u8; 0],
    }

    pub const OEM_LSTM_ONLY: c_int = 1;            // motor LSTM (rede neural), como o --oem 1 de hoje
    pub const PSM_AUTO: c_int = 3;                 // segmentação automática, como o --psm 3 de hoje
    pub const RIL_WORD: c_int = 3;                 // nível "palavra" ao percorrer o resultado

    unsafe extern "C" {                            // funções implementadas em C dentro do tesseract.lib
        pub fn TessVersion() -> *const c_char;     // devolve o texto da versão ("5.5.3")
        pub fn TessDeleteText(text: *const c_char);// libera um texto que o Tesseract alocou

        pub fn TessBaseAPICreate() -> *mut TessBaseAPI;     // cria uma instância vazia
        pub fn TessBaseAPIDelete(handle: *mut TessBaseAPI); // destrói a instância e libera a memória
        pub fn TessBaseAPIInit5(                   // inicia a instância carregando o modelo de um BUFFER
            handle: *mut TessBaseAPI,              // a instância
            data: *const c_char,                   // ponteiro para os bytes do .traineddata
            data_size: c_int,                      // quantos bytes (0 = "data é um caminho de pasta")
            language: *const c_char,               // idioma ("por")
            mode: c_int,                           // motor (OEM)
            configs: *mut *mut c_char,             // arquivos de config extras (não usamos)
            configs_size: c_int,                   // quantos arquivos de config
            vars_vec: *mut *mut c_char,            // nomes de variáveis extras (não usamos)
            vars_values: *mut *mut c_char,         // valores dessas variáveis
            vars_vec_size: usize,                  // quantas variáveis
            set_only_non_debug_params: c_int,      // 0 = aplica todos os parâmetros
        ) -> c_int;                                // 0 = sucesso
        pub fn TessBaseAPISetPageSegMode(handle: *mut TessBaseAPI, mode: c_int); // define o PSM
        pub fn TessBaseAPISetImage(                // entrega a imagem crua, direto da memória
            handle: *mut TessBaseAPI,              // a instância
            imagedata: *const u8,                  // ponteiro para os pixels
            width: c_int,                          // largura em pixels
            height: c_int,                         // altura em pixels
            bytes_per_pixel: c_int,                // 1 = cinza, 3 = RGB, 4 = RGBA
            bytes_per_line: c_int,                 // bytes por linha (pode ter enchimento)
        );
        pub fn TessBaseAPISetSourceResolution(handle: *mut TessBaseAPI, ppi: c_int); // informa o dpi
        pub fn TessBaseAPIRecognize(handle: *mut TessBaseAPI, monitor: *mut std::ffi::c_void) -> c_int; // roda o OCR (0 = ok)
        pub fn TessBaseAPIGetIterator(handle: *mut TessBaseAPI) -> *mut TessResultIterator; // iterador do resultado
        pub fn TessBaseAPIClear(handle: *mut TessBaseAPI); // limpa imagem e resultado, mantém o modelo

        pub fn TessResultIteratorDelete(handle: *mut TessResultIterator); // libera o iterador
        pub fn TessResultIteratorGetPageIterator(handle: *mut TessResultIterator) -> *mut TessPageIterator; // visão de layout
        pub fn TessResultIteratorNext(handle: *mut TessResultIterator, level: c_int) -> c_int; // avança (0 = acabou)
        pub fn TessResultIteratorGetUTF8Text(handle: *const TessResultIterator, level: c_int) -> *mut c_char; // texto atual
        pub fn TessResultIteratorConfidence(handle: *const TessResultIterator, level: c_int) -> c_float; // confiança 0–100
        pub fn TessPageIteratorBoundingBox(        // caixa do elemento atual, em pixels
            handle: *const TessPageIterator,       // o iterador de layout
            level: c_int,                          // nível (palavra)
            left: *mut c_int,                      // saída: esquerda
            top: *mut c_int,                       // saída: topo
            right: *mut c_int,                     // saída: direita
            bottom: *mut c_int,                    // saída: base
        ) -> c_int;                                // 0 = não tem caixa
    }
}

pub fn versao() -> String {
    unsafe { CStr::from_ptr(ffi::TessVersion()) } // lê o texto C (terminado em \0)
        .to_string_lossy()                        // converte para texto do Rust
        .into_owned()
}

pub struct Tesseract {                            // nosso motor:
    handle: *mut ffi::TessBaseAPI,                //   ponteiro para a instância do Tesseract
    idioma: String,                               //   idioma carregado ("por")
}

unsafe impl Send for Tesseract {}                 // permite mover o motor para outra thread (Fase 4),
                                                  // mas nunca usar o mesmo motor em duas ao mesmo tempo

impl Tesseract {
    pub fn new(modelo: &[u8], idioma: &str) -> Result<Self> {
        ensure!(!modelo.is_empty(), "modelo do Tesseract vazio"); // tamanho 0 faria o Tesseract achar que é um caminho
        let tamanho = c_int::try_from(modelo.len())?;   // tamanho do modelo em int do C
        let lang = CString::new(idioma)?;               // "por" no formato de texto do C
        unsafe {                                        // chamadas ao C são "unsafe" no Rust
            let handle = ffi::TessBaseAPICreate();      // cria a instância
            ensure!(!handle.is_null(), "TessBaseAPICreate falhou");
            let rc = ffi::TessBaseAPIInit5(
                handle,
                modelo.as_ptr().cast::<c_char>(),       // ponteiro para os bytes do por.traineddata embutido
                tamanho,                                // quantos bytes
                lang.as_ptr(),                          // idioma
                ffi::OEM_LSTM_ONLY,                     // motor LSTM
                ptr::null_mut(), 0,                     // sem arquivos de config extras
                ptr::null_mut(), ptr::null_mut(), 0,    // sem variáveis extras
                0,                                      // carrega todos os parâmetros
            );
            if rc != 0 {                                // diferente de 0 = falhou
                ffi::TessBaseAPIDelete(handle);         // não deixa a instância vazando
                bail!("TessBaseAPIInit5 falhou (código {rc}) para o idioma '{idioma}'");
            }
            ffi::TessBaseAPISetPageSegMode(handle, ffi::PSM_AUTO); // PSM 3
            Ok(Self { handle, idioma: idioma.to_owned() })         // motor pronto
        }
    }
}

impl OcrEngine for Tesseract {
    fn reconhecer(&mut self, img: &Imagem, idioma: &str) -> Result<Vec<Palavra>> {
        ensure!(idioma == self.idioma, "motor carregado com '{}', pedido '{idioma}'", self.idioma); // idioma certo?
        validar(img)?;                                  // confere tamanhos da imagem antes de passar ao C
        unsafe {
            ffi::TessBaseAPISetImage(                   // entrega a imagem direto da memória
                self.handle,
                img.dados.as_ptr(),                     // ponteiro para os pixels
                img.largura as c_int,
                img.altura as c_int,
                img.bytes_por_pixel as c_int,           // 1 = cinza
                img.bytes_por_linha as c_int,
            );
            ffi::TessBaseAPISetSourceResolution(self.handle, img.dpi as c_int); // informa 300 dpi
            let resultado = if ffi::TessBaseAPIRecognize(self.handle, ptr::null_mut()) != 0 { // roda o OCR
                Err(anyhow::anyhow!("TessBaseAPIRecognize falhou"))
            } else {
                Ok(extrair_palavras(self.handle))       // deu certo → coleta as palavras
            };
            ffi::TessBaseAPIClear(self.handle);         // solta imagem e resultado (o modelo continua carregado)
            resultado
        }
    }
}

impl Drop for Tesseract {                         // executado automaticamente quando o motor sai de uso
    fn drop(&mut self) {
        unsafe { ffi::TessBaseAPIDelete(self.handle) } // libera toda a memória do Tesseract
    }
}

fn validar(img: &Imagem) -> Result<()> {          // proteção: nunca passar ao C um buffer menor que o anunciado
    ensure!(matches!(img.bytes_por_pixel, 1 | 3 | 4), "bytes_por_pixel inválido: {}", img.bytes_por_pixel);
    ensure!(img.largura > 0 && img.altura > 0, "imagem vazia");
    ensure!(img.bytes_por_linha as u64 >= img.largura as u64 * img.bytes_por_pixel as u64,
            "bytes_por_linha menor que a largura");
    ensure!(img.dados.len() as u64 >= img.bytes_por_linha as u64 * img.altura as u64,
            "buffer menor que altura × bytes_por_linha");
    ensure!(img.bytes_por_linha <= i32::MAX as u32 && img.altura <= i32::MAX as u32, "imagem grande demais");
    ensure!(img.dpi > 0, "dpi inválido");
    Ok(())
}

unsafe fn extrair_palavras(handle: *mut ffi::TessBaseAPI) -> Vec<Palavra> {
    let mut palavras = Vec::new();                      // lista vazia
    unsafe {
        let it = ffi::TessBaseAPIGetIterator(handle);   // iterador sobre o resultado
        if it.is_null() {
            return palavras;                            // nada reconhecido → lista vazia
        }
        let pit = ffi::TessResultIteratorGetPageIterator(it); // visão de layout do mesmo iterador (para as caixas)
        loop {                                          // percorre palavra por palavra
            let txt = ffi::TessResultIteratorGetUTF8Text(it, ffi::RIL_WORD); // texto da palavra (UTF-8, com acentos)
            if !txt.is_null() {
                let texto = CStr::from_ptr(txt).to_string_lossy().trim().to_owned(); // copia para o Rust
                ffi::TessDeleteText(txt);               // libera o texto do lado do C
                let confianca: c_float = ffi::TessResultIteratorConfidence(it, ffi::RIL_WORD); // confiança 0–100
                let (mut l, mut t, mut r, mut b) = (0, 0, 0, 0);
                let tem_bbox = ffi::TessPageIteratorBoundingBox(  // caixa da palavra em pixels
                    pit, ffi::RIL_WORD, &mut l, &mut t, &mut r, &mut b) != 0;
                if tem_bbox && confianca >= 0.0 && !texto.is_empty() { // mesmo filtro de hoje (conf < 0 sai)
                    palavras.push(Palavra { texto, bbox: [l as f32, t as f32, r as f32, b as f32], confianca });
                }
            }
            if ffi::TessResultIteratorNext(it, ffi::RIL_WORD) == 0 { // vai para a próxima palavra
                break;                                  // acabou
            }
        }
        ffi::TessResultIteratorDelete(it);              // libera o iterador
    }
    palavras
}
