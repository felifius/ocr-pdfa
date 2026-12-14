//! Windows: põe o ícone (símbolo GRM) e os dados de versão no exe.

fn main() {
    println!("cargo:rerun-if-changed=../../assets/grm.ico");
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut r = winresource::WindowsResource::new();
        r.set_icon("../../assets/grm.ico")
            .set("ProductName", "OCR PDFA v2")
            .set("FileDescription", "OCR PDFA v2")
            .set("OriginalFilename", "OCR_PDFA_v2.exe");
        r.compile()
            .expect("não foi possível embutir o ícone no exe (rc.exe do Windows SDK)");
    }
}
