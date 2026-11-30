//! Retomada por página: cada página reconhecida é guardada em
//! `Logs/retomada/<chave>/p<N>.json` assim que fica pronta. Se o programa cair no
//! meio de um arquivo (falta de energia, janela fechada, cancelamento), na próxima
//! vez só as páginas que faltam passam pelo OCR. Ao concluir o arquivo a pasta é
//! apagada.
//!
//! A chave junta caminho, tamanho e data do PDF e o motor/modelo/dpi: se qualquer
//! um mudar, é outra chave e o arquivo é refeito do zero.

use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde_json::{Value, json};

use crate::ocr::Palavra;
use crate::pipeline::Pagina;

/// Pastas de retomada mais velhas que isso são de arquivos que saíram da Entrada.
const VALIDADE: Duration = Duration::from_secs(30 * 24 * 3600);

pub struct Retomada {
    pasta: PathBuf,
}

impl Retomada {
    /// `None` se não der para ler tamanho/data do PDF (aí não há retomada).
    pub fn abrir(base: &Path, origem: &Path, assinatura: &str) -> Option<Self> {
        let m = fs::metadata(origem).ok()?;
        let data = m
            .modified()
            .ok()?
            .duration_since(SystemTime::UNIX_EPOCH)
            .ok()?;
        let mut h = DefaultHasher::new();
        origem.hash(&mut h);
        m.len().hash(&mut h);
        data.as_nanos().hash(&mut h);
        assinatura.hash(&mut h);
        Some(Self {
            pasta: base.join(format!("{:016x}", h.finish())),
        })
    }

    /// Páginas já reconhecidas numa execução anterior.
    pub fn paginas(&self) -> HashMap<usize, Pagina> {
        let Ok(dir) = fs::read_dir(&self.pasta) else {
            return HashMap::new();
        };
        dir.flatten()
            .filter_map(|e| {
                let nome = e.file_name().into_string().ok()?;
                let n: usize = nome
                    .strip_prefix('p')?
                    .strip_suffix(".json")?
                    .parse()
                    .ok()?;
                let v: Value = serde_json::from_slice(&fs::read(e.path()).ok()?).ok()?;
                Some((n, de_json(&v)?))
            })
            .collect()
    }

    /// Guarda uma página reconhecida. Só `Pagina::Ocr`; falha ao gravar só faz
    /// perder a retomada desta página.
    pub fn gravar(&self, pag: usize, p: &Pagina) {
        let Some(v) = para_json(p) else { return };
        if fs::create_dir_all(&self.pasta).is_err() {
            return;
        }
        let destino = self.pasta.join(format!("p{pag}.json"));
        let tmp = self.pasta.join(format!("p{pag}.json.tmp"));
        // temporário + renomear: queda de energia no meio não deixa JSON quebrado
        if fs::write(&tmp, v.to_string()).is_ok() {
            let _ = fs::rename(&tmp, &destino);
        }
    }

    pub fn apagar(&self) {
        let _ = fs::remove_dir_all(&self.pasta);
    }
}

/// Apaga retomadas esquecidas (o PDF saiu da Entrada antes de terminar).
pub fn limpar_antigas(base: &Path) {
    let Ok(dir) = fs::read_dir(base) else { return };
    for e in dir.flatten() {
        let velha = e
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|d| d.elapsed().ok())
            .is_some_and(|idade| idade > VALIDADE);
        if velha {
            let _ = fs::remove_dir_all(e.path());
        }
    }
}

fn para_json(p: &Pagina) -> Option<Value> {
    let Pagina::Ocr {
        palavras,
        largura,
        altura,
        aviso,
    } = p
    else {
        return None;
    };
    let palavras: Vec<Value> = palavras
        .iter()
        .map(|w| {
            json!([
                w.texto,
                w.bbox[0],
                w.bbox[1],
                w.bbox[2],
                w.bbox[3],
                w.confianca
            ])
        })
        .collect();
    Some(json!({"largura": largura, "altura": altura, "aviso": aviso, "palavras": palavras}))
}

fn de_json(v: &Value) -> Option<Pagina> {
    let num = |x: &Value| x.as_f64().map(|f| f as f32);
    let palavras = v["palavras"]
        .as_array()?
        .iter()
        .map(|w| {
            let w = w.as_array()?;
            Some(Palavra {
                texto: w.first()?.as_str()?.to_owned(),
                bbox: [
                    num(w.get(1)?)?,
                    num(w.get(2)?)?,
                    num(w.get(3)?)?,
                    num(w.get(4)?)?,
                ],
                confianca: num(w.get(5)?)?,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    Some(Pagina::Ocr {
        palavras,
        largura: v["largura"].as_u64()? as u32,
        altura: v["altura"].as_u64()? as u32,
        aviso: v["aviso"].as_str().map(str::to_owned),
    })
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn grava_le_e_muda_de_chave_quando_o_pdf_muda() {
        let base = std::env::temp_dir().join(format!("ocrpdfa-ret-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        let pdf = base.join("a.pdf");
        fs::write(&pdf, b"123").unwrap();
        let r = Retomada::abrir(&base.join("retomada"), &pdf, "Tesseract-best-300").unwrap();
        let pagina = Pagina::Ocr {
            palavras: vec![Palavra {
                texto: "Ação \"x\"".into(),
                bbox: [1.5, 2.0, 30.25, 40.0],
                confianca: 91.0,
            }],
            largura: 2480,
            altura: 3508,
            aviso: Some("refeita com o Tesseract".into()),
        };
        r.gravar(3, &pagina);
        r.gravar(4, &Pagina::ComTexto); // não guarda
        let lidas = r.paginas();
        assert_eq!(lidas.len(), 1);
        match &lidas[&3] {
            Pagina::Ocr {
                palavras,
                largura,
                aviso,
                ..
            } => {
                assert_eq!(palavras[0].texto, "Ação \"x\"");
                assert_eq!(palavras[0].bbox, [1.5, 2.0, 30.25, 40.0]);
                assert_eq!(*largura, 2480);
                assert_eq!(aviso.as_deref(), Some("refeita com o Tesseract"));
            }
            outra => panic!("{outra:?}"),
        }
        // outro modo ou PDF alterado: outra chave, nada reaproveitado
        let outro = Retomada::abrir(&base.join("retomada"), &pdf, "Paddle-300").unwrap();
        assert!(outro.paginas().is_empty());
        fs::write(&pdf, b"1234").unwrap();
        let mudou = Retomada::abrir(&base.join("retomada"), &pdf, "Tesseract-best-300").unwrap();
        assert!(mudou.paginas().is_empty());
        r.apagar();
        assert!(r.paginas().is_empty());
        fs::remove_dir_all(&base).unwrap();
    }
}
