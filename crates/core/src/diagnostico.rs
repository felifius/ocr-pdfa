//! Diagnóstico do ambiente (substitui `diagnostico.py` + instalar dependências):
//! config, pastas com permissão de escrita, espaço em disco, RAM, núcleos,
//! pdfium e os modelos embutidos.

use std::fs;
use std::path::Path;
use std::time::Instant;

use crate::config::Config;
use crate::lote::Pastas;
use crate::ocr::paddle::{self, Paddle};
use crate::ocr::tesseract::{self, Tesseract};
use crate::{MODELO_BEST, MODELO_FAST, MODELO_PADDLE_DET, MODELO_PADDLE_REC, perfil, sistema};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Nivel {
    Ok,
    Alerta,
    Erro,
}

#[derive(Debug, Clone)]
pub struct Linha {
    pub nome: String,
    pub nivel: Nivel,
    pub status: String,
    pub detalhe: String,
}

impl Linha {
    fn new(
        nome: &str,
        nivel: Nivel,
        status: impl Into<String>,
        detalhe: impl Into<String>,
    ) -> Self {
        Self {
            nome: nome.into(),
            nivel,
            status: status.into(),
            detalhe: detalhe.into(),
        }
    }

    /// `Nome..............STATUS` + detalhe recuado, como o `diagnostico.py`.
    pub fn texto(&self) -> String {
        let pontos = ".".repeat(26usize.saturating_sub(self.nome.chars().count()).max(3));
        let mut t = format!("{}{pontos}{}\n", self.nome, self.status);
        if !self.detalhe.is_empty() {
            t.push_str(&format!("   {}\n", self.detalhe));
        }
        t
    }
}

/// Pasta existe (ou foi criada) e aceita criar e apagar um arquivo.
fn checar_pasta(nome: &str, pasta: &Path) -> Linha {
    let criada = !pasta.exists();
    if let Err(e) = fs::create_dir_all(pasta) {
        return Linha::new(
            nome,
            Nivel::Erro,
            "ERRO",
            format!("{} ({e})", pasta.display()),
        );
    }
    let teste = pasta.join(format!(".ocrpdfa-teste-{}", std::process::id()));
    match fs::write(&teste, b"ok").and_then(|()| fs::remove_file(&teste)) {
        Ok(()) => Linha::new(
            nome,
            Nivel::Ok,
            if criada { "OK (criada)" } else { "OK" },
            pasta.display().to_string(),
        ),
        Err(e) => {
            let _ = fs::remove_file(&teste);
            Linha::new(
                nome,
                Nivel::Erro,
                "ERRO",
                format!("sem permissão de escrita em {} ({e})", pasta.display()),
            )
        }
    }
}

/// Roda o diagnóstico. `pdfium` é o resultado de ter carregado o pdfium.dll.
/// Devolve as linhas e se está tudo pronto para processar (alertas não impedem).
pub fn diagnosticar(base: &Path, pdfium: Result<(), String>) -> (Vec<Linha>, bool) {
    let mut l = Vec::new();

    let cfg = Config::carregar(base);
    match &cfg {
        Ok(_) => l.push(Linha::new("Configuração", Nivel::Ok, "OK", "")),
        Err(e) => l.push(Linha::new(
            "Configuração",
            Nivel::Erro,
            "ERRO",
            format!("{e:#}"),
        )),
    }

    match pdfium {
        Ok(()) => l.push(Linha::new("pdfium", Nivel::Ok, "OK", "")),
        Err(e) => l.push(Linha::new("pdfium", Nivel::Erro, "ERRO", e)),
    }

    for (nome, modelo) in [("Modelo best", MODELO_BEST), ("Modelo fast", MODELO_FAST)] {
        let t = Instant::now();
        match Tesseract::new(modelo, "por") {
            Ok(_) => l.push(Linha::new(
                nome,
                Nivel::Ok,
                "OK",
                format!(
                    "Tesseract {}, carregou em {} ms",
                    tesseract::versao(),
                    t.elapsed().as_millis()
                ),
            )),
            Err(e) => l.push(Linha::new(nome, Nivel::Erro, "ERRO", format!("{e:#}"))),
        }
    }

    // o Máximo cai no Tesseract sem o ONNX Runtime, então é alerta, não erro
    let t = Instant::now();
    let pasta_ort = paddle::pasta_padrao();
    match Paddle::new(&pasta_ort, MODELO_PADDLE_DET, MODELO_PADDLE_REC) {
        Ok(_) => l.push(Linha::new(
            "PaddleOCR (Máximo)",
            Nivel::Ok,
            "OK",
            format!("PP-OCRv6, carregou em {} ms", t.elapsed().as_millis()),
        )),
        Err(e) => l.push(Linha::new(
            "PaddleOCR (Máximo)",
            Nivel::Alerta,
            "ALERTA",
            format!("{e:#}; o modo Máximo vai usar o Tesseract best"),
        )),
    }

    if let Ok(cfg) = &cfg {
        let pastas = Pastas::new(base, cfg);
        for (nome, pasta) in [
            ("Pasta Entrada", &pastas.entrada),
            ("Pasta Saída", &pastas.saida),
            ("Pasta Backup", &pastas.backup),
            ("Pasta Logs", &pastas.logs),
            ("Pasta Relatórios", &pastas.relatorios),
        ] {
            l.push(checar_pasta(nome, pasta));
        }

        // a Saída é onde mais se grava; avisa com menos de 1 GB
        match sistema::disco_livre_mb(&pastas.saida) {
            Some(mb) if mb > 1024 => l.push(Linha::new(
                "Espaço em disco",
                Nivel::Ok,
                format!("OK ({:.1} GB livres)", mb as f64 / 1024.0),
                "",
            )),
            Some(mb) => l.push(Linha::new(
                "Espaço em disco",
                Nivel::Alerta,
                format!("ALERTA ({mb} MB livres)"),
                "pouco espaço na pasta Saída",
            )),
            None => l.push(Linha::new(
                "Espaço em disco",
                Nivel::Alerta,
                "ALERTA",
                "não foi possível medir",
            )),
        }

        let nucleos = sistema::nucleos_fisicos();
        let ram = sistema::ram_livre_mb();
        let p = perfil(cfg.modo, cfg.modelo);
        let d = sistema::dimensionar(cfg.jobs, nucleos, ram, sistema::ram_por_worker_mb(&p));
        l.push(Linha::new(
            "Núcleos",
            Nivel::Ok,
            format!("OK ({nucleos} físicos)"),
            "",
        ));
        let ram_txt = ram
            .map(|r| format!("{r} MB livres"))
            .unwrap_or_else(|| "desconhecida".into());
        let nivel_ram = if ram.is_some_and(|r| r < 500) {
            Nivel::Alerta
        } else {
            Nivel::Ok
        };
        let status_ram = if nivel_ram == Nivel::Ok {
            "OK"
        } else {
            "ALERTA"
        };
        l.push(Linha::new(
            "Memória RAM",
            nivel_ram,
            format!("{status_ram} ({ram_txt})"),
            format!("{} worker(s) de OCR no modo atual", d.workers),
        ));
    }

    let pronto = l.iter().all(|x| x.nivel != Nivel::Erro);
    (l, pronto)
}

/// Texto completo, com cabeçalho e resultado, para o log da tela.
pub fn relatorio_texto(linhas: &[Linha], pronto: bool) -> String {
    let igual = "=".repeat(60);
    let mut t = format!("{igual}\nOCR PDFA v2 - DIAGNÓSTICO DE AMBIENTE\n{igual}\n\n");
    for x in linhas {
        t.push_str(&x.texto());
    }
    let erros = linhas.iter().filter(|x| x.nivel == Nivel::Erro).count();
    t.push_str(&format!("\n{igual}\n"));
    if pronto {
        t.push_str("STATUS: SISTEMA PRONTO PARA PRODUÇÃO\n");
    } else {
        t.push_str(&format!(
            "STATUS: {erros} PROBLEMA(S) DETECTADO(S)\nCORRIJA O AMBIENTE ANTES DE EXECUTAR O OCR\n"
        ));
    }
    t.push_str(&format!("{igual}\n"));
    t
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn diagnostico_com_config_e_sem_config() {
        let base = std::env::temp_dir().join(format!("ocrpdfa-diag-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("Config")).unwrap();

        let (linhas, pronto) = diagnosticar(&base, Err("pdfium.dll não encontrado".into()));
        assert!(!pronto);
        assert_eq!(linhas[0].nivel, Nivel::Erro, "sem config.ini");

        fs::write(
            base.join("Config/config.ini"),
            "[GERAL]\nEntrada=Entrada\nSaida=Saida\nIdioma=por\nJobs=2\nOutputType=pdfa\n",
        )
        .unwrap();
        let (linhas, pronto) = diagnosticar(&base, Ok(()));
        let texto = relatorio_texto(&linhas, pronto);
        assert!(pronto, "{texto}");
        assert!(
            texto.contains("Pasta Entrada.............OK (criada)"),
            "{texto}"
        );
        assert!(texto.contains("Modelo best...............OK"));
        assert!(texto.contains("SISTEMA PRONTO"));
        assert!(base.join("Entrada").is_dir() && base.join("Saida").is_dir());
        fs::remove_dir_all(&base).unwrap();
    }
}
