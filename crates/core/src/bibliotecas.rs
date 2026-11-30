//! Onde ficam as DLLs. Na distribuição elas vão na subpasta `bibliotecas`, ao lado
//! do exe (pdfium, onnxruntime e as 4 do Visual C++), para o usuário ver só o
//! programa e uma pasta. Sem essa subpasta, procura ao lado do exe, como antes.
//! Na primeira vez, cria também o `Config\config.ini` padrão.

use std::path::{Path, PathBuf};

use crate::config::{self, Config};

pub const PASTA: &str = "bibliotecas";

/// Pasta das DLLs: `<exe>\bibliotecas` se existir, senão a própria pasta do exe.
pub fn pasta(pasta_exe: &Path) -> PathBuf {
    let sub = pasta_exe.join(PASTA);
    if sub.is_dir() {
        sub
    } else {
        pasta_exe.to_path_buf()
    }
}

/// Pasta do executável em execução.
pub fn pasta_exe() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| ".".into())
}

/// Chamar no início do programa. Aponta o Windows para a pasta das DLLs: o
/// `onnxruntime.dll` depende das DLLs do Visual C++, e o Windows só as procura
/// ao lado do exe e no sistema, não ao lado de quem pediu. Devolve a pasta.
pub fn preparar(pasta_exe: &Path) -> PathBuf {
    let p = pasta(pasta_exe);
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn SetDllDirectoryW(caminho: *const u16) -> i32;
        }
        let largo: Vec<u16> = p.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: string UTF-16 terminada em zero, viva durante a chamada.
        unsafe {
            SetDllDirectoryW(largo.as_ptr());
        }
    }
    p
}

/// Cria o `Config\config.ini` padrão se ainda não existir (primeira execução de
/// quem recebeu só o exe e a pasta `bibliotecas`).
pub fn garantir_config(base: &Path) {
    let arquivo = Config::arquivo(base);
    if !arquivo.exists() {
        if let Some(p) = arquivo.parent() {
            let _ = std::fs::create_dir_all(p);
        }
        let _ = std::fs::write(&arquivo, config::PADRAO);
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn usa_a_subpasta_se_existir_e_cria_o_config() {
        let d = std::env::temp_dir().join(format!("ocrpdfa-bib-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        assert_eq!(pasta(&d), d);
        std::fs::create_dir_all(d.join(PASTA)).unwrap();
        assert_eq!(pasta(&d), d.join(PASTA));
        garantir_config(&d);
        assert!(Config::carregar(&d).is_ok());
        std::fs::remove_dir_all(&d).unwrap();
    }
}
