use std::env;                                       // ler variáveis de ambiente do cargo
use std::path::PathBuf;                             // montar caminhos

fn main() {
    let modelo = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap()) // pasta do crate core
        .join("../../assets/por.traineddata");                          // onde o modelo deve estar
    println!("cargo:rerun-if-changed={}", modelo.display());            // recompila se o modelo mudar
    if !modelo.is_file() {                                              // modelo não baixado?
        panic!(
            "Modelo não encontrado: {}\nBaixe o por.traineddata (ver BUILD.md, passo 3).",
            modelo.display()
        );
    }
    linkar_tesseract();                                                 // diz ao linker onde está o Tesseract
}

#[cfg(windows)]                                     // só no Windows:
fn linkar_tesseract() {
    vcpkg::Config::new()
        .emit_includes(false)                       // não precisamos dos .h (o binding é à mão)
        .find_package("tesseract")                  // acha tesseract.lib + leptonica + dependências no vcpkg
        .unwrap_or_else(|e| panic!("vcpkg não encontrou o tesseract:x64-windows-static: {e}\nVer BUILD.md, passo 2."));
    for lib in ["ws2_32", "crypt32", "secur32", "bcrypt", "advapi32", "user32", "normaliz", "iphlpapi", "xmllite"] {
        println!("cargo:rustc-link-lib={lib}");     // bibliotecas do próprio Windows que as dependências usam
    }
}

#[cfg(not(windows))]                                // no Linux (só para desenvolver/testar):
fn linkar_tesseract() {
    println!("cargo:rustc-link-lib=tesseract");     // usa a libtesseract instalada no sistema
}
