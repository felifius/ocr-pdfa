use std::env;
use std::path::PathBuf;

fn main() {
    // Os modelos são embutidos com include_bytes!; sem eles a compilação falha com
    // uma mensagem obscura, então verificamos aqui e explicamos o que fazer.
    let assets = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap()).join("../../assets");
    for nome in [
        "por_best.traineddata",
        "por_fast.traineddata",
        "ppocrv6_det_small.onnx",
        "ppocrv6_rec_small.onnx",
    ] {
        let modelo = assets.join(nome);
        println!("cargo:rerun-if-changed={}", modelo.display());
        if !modelo.is_file() {
            panic!(
                "Modelo não encontrado: {}\nBaixe o {nome} (ver BUILD.md, passo 3).",
                modelo.display()
            );
        }
    }

    linkar_tesseract();
}

/// Windows: Tesseract + Leptonica + dependências estáticas do vcpkg (x64-windows-static,
/// escolhido pelo vcpkg-rs porque o .cargo/config.toml liga o +crt-static).
#[cfg(windows)]
fn linkar_tesseract() {
    vcpkg::Config::new()
        .emit_includes(false)
        .find_package("tesseract")
        .unwrap_or_else(|e| {
            panic!(
                "vcpkg não encontrou o tesseract:x64-windows-static: {e}\nVer BUILD.md, passo 2."
            )
        });
    // Bibliotecas do sistema usadas pelas dependências estáticas (curl/schannel,
    // libarchive, sockets do Tesseract). O vcpkg-rs não emite essas.
    for lib in [
        "ws2_32", "crypt32", "secur32", "bcrypt", "advapi32", "user32", "normaliz", "iphlpapi",
        "xmllite",
    ] {
        println!("cargo:rustc-link-lib={lib}");
    }
}

/// Fora do Windows (só desenvolvimento/CI): libtesseract do sistema, dinâmica.
#[cfg(not(windows))]
fn linkar_tesseract() {
    println!("cargo:rustc-link-lib=tesseract");
    println!("cargo:rustc-link-lib=leptonica");
}
