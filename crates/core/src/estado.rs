//! `Logs/estado.json`: retomada inteligente (ADR-004), no mesmo formato do Python
//! (`estado.py`). Chave = caminho do PDF na Entrada; valor = `{"status", "tentativas"}`.
//!
//! O arquivo é lido e regravado com `serde_json::Map` (preserva a ordem e campos
//! que não conhecemos). Gravação atômica: `.tmp` ao lado e renomeia.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde_json::{Map, Value, json};

pub const PENDENTE: &str = "PENDENTE";
pub const PROCESSANDO: &str = "PROCESSANDO";
pub const OK: &str = "OK";
pub const ERRO: &str = "ERRO";

/// Rótulo da decisão, igual a `motivo_decisao` do Python (vai para o log).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Motivo {
    Novo,
    ReprocessarSemSaida,
    IgnoradoOk,
    IgnoradoMaxTentativas,
    Reprocessar,
}

impl Motivo {
    pub fn rotulo(self) -> &'static str {
        match self {
            Motivo::Novo => "NOVO",
            Motivo::ReprocessarSemSaida => "REPROCESSAR_SEM_SAIDA",
            Motivo::IgnoradoOk => "IGNORADO_OK",
            Motivo::IgnoradoMaxTentativas => "IGNORADO_MAX_TENTATIVAS",
            Motivo::Reprocessar => "REPROCESSAR",
        }
    }
}

pub struct Estado {
    caminho: PathBuf,
    mapa: Map<String, Value>,
}

impl Estado {
    /// Abre o estado. Arquivo ausente → cria vazio. Vazio → começa novo.
    /// Corrompido → copia para `estado.json.corrompido` e começa novo (não trava).
    /// Devolve também um aviso para mostrar ao usuário, quando houver.
    pub fn abrir(caminho: &Path) -> Result<(Self, Option<String>)> {
        let mut estado = Self {
            caminho: caminho.to_path_buf(),
            mapa: Map::new(),
        };
        if !caminho.exists() {
            estado.salvar()?;
            return Ok((estado, None));
        }
        let aviso = match fs::read_to_string(caminho) {
            Ok(t) if t.trim().is_empty() => {
                Some("arquivo de estado estava vazio. Iniciando novo.".to_owned())
            }
            Ok(t) => match serde_json::from_str::<Value>(t.trim()) {
                Ok(Value::Object(m)) => {
                    estado.mapa = m;
                    None
                }
                Ok(_) => Some(estado.descartar_corrompido("não é um objeto JSON")?),
                Err(e) => Some(estado.descartar_corrompido(&e.to_string())?),
            },
            Err(e) => Some(estado.descartar_corrompido(&e.to_string())?),
        };
        Ok((estado, aviso))
    }

    fn descartar_corrompido(&mut self, motivo: &str) -> Result<String> {
        let mut copia = self.caminho.as_os_str().to_owned();
        copia.push(".corrompido");
        let _ = fs::copy(&self.caminho, PathBuf::from(copia));
        self.mapa.clear();
        self.salvar()?;
        Ok(format!(
            "falha ao ler estado.json ({motivo}). Criado backup .corrompido e iniciado novo."
        ))
    }

    /// Grava com recuo de 4 espaços e acentos sem escape (`indent=4, ensure_ascii=False`).
    pub fn salvar(&self) -> Result<()> {
        let mut texto = Vec::new();
        let fmt = serde_json::ser::PrettyFormatter::with_indent(b"    ");
        let mut ser = serde_json::Serializer::with_formatter(&mut texto, fmt);
        serde::Serialize::serialize(&self.mapa, &mut ser)?;
        if let Some(p) = self.caminho.parent() {
            fs::create_dir_all(p)?;
        }
        let mut tmp = self.caminho.as_os_str().to_owned();
        tmp.push(".tmp");
        let tmp = PathBuf::from(tmp);
        let r = fs::write(&tmp, &texto).and_then(|()| fs::rename(&tmp, &self.caminho));
        if r.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        r.with_context(|| {
            format!(
                "ERRO CRÍTICO ao salvar estado em {}",
                self.caminho.display()
            )
        })
    }

    fn registro(&mut self, arquivo: &str, novo: Value) -> &mut Map<String, Value> {
        let v = self.mapa.entry(arquivo.to_owned()).or_insert(novo);
        if !v.is_object() {
            *v = json!({});
        }
        v.as_object_mut().unwrap()
    }

    pub fn iniciar(&mut self, arquivo: &str) -> Result<()> {
        self.registro(arquivo, json!({"status": PENDENTE, "tentativas": 0}))
            .insert("status".into(), PROCESSANDO.into());
        self.salvar()
    }

    pub fn marcar_ok(&mut self, arquivo: &str) -> Result<()> {
        self.registro(arquivo, json!({}))
            .insert("status".into(), OK.into());
        self.salvar()
    }

    pub fn marcar_erro(&mut self, arquivo: &str) -> Result<()> {
        let r = self.registro(arquivo, json!({"tentativas": 0}));
        let n = r.get("tentativas").and_then(Value::as_u64).unwrap_or(0);
        r.insert("status".into(), ERRO.into());
        r.insert("tentativas".into(), (n + 1).into());
        self.salvar()
    }

    pub fn status(&self, arquivo: &str) -> &str {
        self.mapa
            .get(arquivo)
            .and_then(|r| r.get("status"))
            .and_then(Value::as_str)
            .unwrap_or(PENDENTE)
    }

    pub fn tentativas(&self, arquivo: &str) -> u64 {
        self.mapa
            .get(arquivo)
            .and_then(|r| r.get("tentativas"))
            .and_then(Value::as_u64)
            .unwrap_or(0)
    }

    /// Decide se processa e por quê. Só ignora quando o status é OK **e** a saída
    /// existe (com ou sem `_CONFERIR`); depois de `max_tentativas` falhas, ignora (0 = sem limite; no Python,
    /// 0 fazia ignorar tudo).
    pub fn decidir(&self, arquivo: &str, saida: &Path, max_tentativas: u32) -> (bool, Motivo) {
        let status = self.status(arquivo);
        let tentativas = self.tentativas(arquivo);
        if status == OK {
            return if saida.exists() || crate::fileops::caminho_conferir(saida).exists() {
                (false, Motivo::IgnoradoOk)
            } else {
                (true, Motivo::ReprocessarSemSaida)
            };
        }
        let estourou = max_tentativas > 0 && tentativas >= u64::from(max_tentativas);
        if status == PENDENTE && tentativas == 0 {
            // o Python devolvia NOVO mesmo quando ignorava; com 0 = sem limite isso não ocorre
            return (!estourou, Motivo::Novo);
        }
        if estourou {
            return (false, Motivo::IgnoradoMaxTentativas);
        }
        (true, Motivo::Reprocessar)
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    fn pasta(nome: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ocrpdfa-estado-{nome}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn formato_igual_ao_python() {
        let d = pasta("formato");
        let arq = d.join("estado.json");
        let (mut e, aviso) = Estado::abrir(&arq).unwrap();
        assert!(aviso.is_none());
        assert_eq!(fs::read_to_string(&arq).unwrap(), "{}");
        e.iniciar(r"C:\App\Entrada\Contratação.pdf").unwrap();
        e.marcar_erro(r"C:\App\Entrada\Contratação.pdf").unwrap();
        e.iniciar(r"C:\App\Entrada\b.pdf").unwrap();
        e.marcar_ok(r"C:\App\Entrada\b.pdf").unwrap();
        // saída de json.dump(estado, f, indent=4, ensure_ascii=False)
        let esperado = r#"{
    "C:\\App\\Entrada\\Contratação.pdf": {
        "status": "ERRO",
        "tentativas": 1
    },
    "C:\\App\\Entrada\\b.pdf": {
        "status": "OK",
        "tentativas": 0
    }
}"#;
        assert_eq!(fs::read_to_string(&arq).unwrap(), esperado);
        assert!(!d.join("estado.json.tmp").exists());

        // relê o que o Python gravou e mantém campos desconhecidos
        fs::write(&arq, "{\"x.pdf\": {\"status\": \"OK\", \"extra\": 1}}").unwrap();
        let (mut e, _) = Estado::abrir(&arq).unwrap();
        assert_eq!(e.status("x.pdf"), OK);
        e.marcar_erro("x.pdf").unwrap();
        let v: Value = serde_json::from_str(&fs::read_to_string(&arq).unwrap()).unwrap();
        assert_eq!(
            v["x.pdf"],
            json!({"status": "ERRO", "extra": 1, "tentativas": 1})
        );
    }

    #[test]
    fn corrompido_vira_backup_e_vazio_comeca_novo() {
        let d = pasta("corrompido");
        let arq = d.join("estado.json");
        fs::write(&arq, "{ quebrado").unwrap();
        let (e, aviso) = Estado::abrir(&arq).unwrap();
        assert!(aviso.unwrap().contains("corrompido"));
        assert_eq!(e.status("a"), PENDENTE);
        assert_eq!(
            fs::read_to_string(d.join("estado.json.corrompido")).unwrap(),
            "{ quebrado"
        );
        assert_eq!(fs::read_to_string(&arq).unwrap(), "{}");

        fs::write(&arq, "  \n").unwrap();
        let (_, aviso) = Estado::abrir(&arq).unwrap();
        assert!(aviso.unwrap().contains("vazio"));
    }

    #[test]
    fn regras_de_retomada() {
        let d = pasta("retomada");
        let (mut e, _) = Estado::abrir(&d.join("estado.json")).unwrap();
        let saida = d.join("saida.pdf");

        assert_eq!(e.decidir("a", &saida, 3), (true, Motivo::Novo));

        e.marcar_ok("a").unwrap();
        assert_eq!(
            e.decidir("a", &saida, 3),
            (true, Motivo::ReprocessarSemSaida)
        );
        fs::write(&saida, b"%PDF").unwrap();
        assert_eq!(e.decidir("a", &saida, 3), (false, Motivo::IgnoradoOk));

        for _ in 0..2 {
            e.iniciar("b").unwrap();
            e.marcar_erro("b").unwrap();
        }
        assert_eq!(e.decidir("b", &saida, 3), (true, Motivo::Reprocessar));
        e.marcar_erro("b").unwrap();
        assert_eq!(e.tentativas("b"), 3);
        assert_eq!(
            e.decidir("b", &saida, 3),
            (false, Motivo::IgnoradoMaxTentativas)
        );
        // 0 = sem limite
        assert_eq!(e.decidir("b", &saida, 0), (true, Motivo::Reprocessar));
        assert_eq!(e.decidir("novo", &saida, 0), (true, Motivo::Novo));

        // PROCESSANDO (o programa caiu no meio) é reprocessado
        e.iniciar("c").unwrap();
        assert_eq!(e.decidir("c", &saida, 3), (true, Motivo::Reprocessar));
    }
}
