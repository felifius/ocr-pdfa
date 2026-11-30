//! `Logs/processamento.log` no formato do `logger.py`:
//!
//! ```text
//! [2026-11-18T21:05:03.123456] OK - Processado com sucesso (local)
//! {"arquivo": "C:\\App\\Entrada\\a.pdf"}
//!
//! ```
//! e `Logs/erro_execucao.log` para erros fatais.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde_json::Value;

/// Data/hora local como `datetime.now().isoformat()`.
pub fn agora_iso() -> String {
    chrono::Local::now()
        .naive_local()
        .format("%Y-%m-%dT%H:%M:%S%.6f")
        .to_string()
}

/// `json.dumps(v, ensure_ascii=False)`: separadores ", " e ": ".
pub fn json_python(v: &Value) -> String {
    match v {
        Value::Array(a) => {
            let itens: Vec<_> = a.iter().map(json_python).collect();
            format!("[{}]", itens.join(", "))
        }
        Value::Object(m) => {
            let itens: Vec<_> = m
                .iter()
                .map(|(k, v)| format!("{}: {}", Value::String(k.clone()), json_python(v)))
                .collect();
            format!("{{{}}}", itens.join(", "))
        }
        outro => outro.to_string(),
    }
}

pub struct Logger {
    caminho: PathBuf,
    /// Um escritor por vez (a Fase 4 grava de várias threads).
    trava: Mutex<()>,
}

impl Logger {
    pub fn new(caminho: &Path) -> Self {
        if let Some(p) = caminho.parent() {
            let _ = fs::create_dir_all(p);
        }
        Self {
            caminho: caminho.to_path_buf(),
            trava: Mutex::new(()),
        }
    }

    fn escrever(&self, tipo: &str, msg: &str, dados: Option<Value>) {
        let mut texto = format!("[{}] {tipo} - {msg}\n", agora_iso());
        // `if dados:` do Python: None e {} vazio não geram linha
        if let Some(d) =
            dados.filter(|d| !d.is_null() && d.as_object().is_none_or(|m| !m.is_empty()))
        {
            texto.push_str(&json_python(&d));
            texto.push('\n');
        }
        texto.push('\n');
        let _g = self.trava.lock().unwrap_or_else(|e| e.into_inner());
        // falha de log não pode derrubar o processamento
        if let Ok(mut f) = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.caminho)
        {
            let _ = f.write_all(texto.as_bytes());
        }
    }

    pub fn info(&self, msg: &str, dados: Option<Value>) {
        self.escrever("INFO", msg, dados);
    }

    pub fn ok(&self, msg: &str, dados: Option<Value>) {
        self.escrever("OK", msg, dados);
    }

    pub fn erro(&self, msg: &str, dados: Option<Value>) {
        self.escrever("ERRO", msg, dados);
    }
}

/// `_gravar_erro_log`: bloco com data, mensagem e detalhes, entre linhas de `=`.
pub fn gravar_erro_execucao(caminho: &Path, mensagem: &str, detalhes: Option<&str>) {
    if let Some(p) = caminho.parent() {
        let _ = fs::create_dir_all(p);
    }
    let linha = "=".repeat(80);
    let mut texto = format!("{linha}\n{}\n{mensagem}\n", agora_iso());
    if let Some(d) = detalhes {
        texto.push_str(d);
        texto.push_str("\n\n");
    }
    texto.push_str(&format!("{linha}\n\n"));
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(caminho) {
        let _ = f.write_all(texto.as_bytes());
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    use serde_json::json;

    #[test]
    fn json_igual_ao_python() {
        let v = json!({"arquivo": "C:\\a\\Ação.pdf", "n": 3, "t": 1.5, "l": [1, "x"], "v": null});
        assert_eq!(
            json_python(&v),
            r#"{"arquivo": "C:\\a\\Ação.pdf", "n": 3, "t": 1.5, "l": [1, "x"], "v": null}"#
        );
    }

    #[test]
    fn linhas_do_log() {
        let d = std::env::temp_dir().join(format!("ocrpdfa-log-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        let log = Logger::new(&d.join("Logs").join("processamento.log"));
        log.ok("Processado", Some(json!({"arquivo": "a.pdf"})));
        log.info("Sem dados", None);
        log.erro("Vazio", Some(json!({})));
        let t = fs::read_to_string(d.join("Logs").join("processamento.log")).unwrap();
        let linhas: Vec<_> = t.split('\n').collect();
        assert!(linhas[0].starts_with('[') && linhas[0].ends_with("] OK - Processado"));
        assert_eq!(linhas[1], r#"{"arquivo": "a.pdf"}"#);
        assert_eq!(linhas[2], "");
        assert!(linhas[3].ends_with("] INFO - Sem dados"));
        assert_eq!(linhas[4], "");
        assert!(linhas[5].ends_with("] ERRO - Vazio"));
        assert_eq!(linhas[6..], ["", ""]);
        assert_eq!(agora_iso().len(), 26);
        fs::remove_dir_all(&d).unwrap();
    }
}
