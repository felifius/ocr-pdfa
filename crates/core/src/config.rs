//! `Config/config.ini`, com as mesmas chaves e regras do Python
//! (`processar.py` lê com configparser; `iniciar.py::_atualizar_config_arquivo` edita).
//!
//! Leitura no estilo configparser: seções e chaves sem diferenciar maiúsculas,
//! comentários em linhas que começam com `#` ou `;`, valor sem espaços nas pontas.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Modo {
    Leve,
    Normal,
    Maximo,
}

/// Modelo do Tesseract. `Auto` = Leve usa fast, Normal/Máximo usam best.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Modelo {
    Auto,
    Best,
    Fast,
}

#[derive(Debug, Clone)]
pub struct Config {
    pub entrada: PathBuf,
    pub saida: PathBuf,
    pub backup: PathBuf,
    pub idioma: String,
    /// 0 = automático (usado na Fase 4).
    pub jobs: u32,
    pub pdfa: bool,
    pub redo_ocr: bool,
    pub somente_pdfa: bool,
    pub remover_pdfa: bool,
    /// 0 = sem limite.
    pub max_tentativas: u32,
    /// A saída fica com a data de modificação do original (padrão True).
    pub manter_data: bool,
    pub modo: Modo,
    pub modelo: Modelo,
}

/// Seção (maiúscula) -> chave (minúscula) -> valor.
pub type Ini = HashMap<String, HashMap<String, String>>;

/// Valores como estão escritos no arquivo (para a janela de configurações).
/// Arquivo ausente → vazio.
pub fn ler_brutos(caminho: &Path) -> Ini {
    ler_ini(&ler_texto(caminho).unwrap_or_default())
}

/// O config.ini que vai na distribuição (base para recriar um arquivo que sumiu).
pub const PADRAO: &str = include_str!("../../../assets/config.padrao.ini");

/// Lê o config.ini aceitando UTF-8 (com ou sem BOM, que o Bloco de Notas grava) e
/// também o "ANSI" do Windows (Windows-1252), comum em arquivo vindo do Python
/// ou editado em programa antigo. Sem isso o arquivo inteiro era recusado.
pub fn ler_texto(caminho: &Path) -> std::io::Result<String> {
    let bytes = fs::read(caminho)?;
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
    Ok(match std::str::from_utf8(bytes) {
        Ok(t) => t.to_owned(),
        Err(_) => bytes.iter().map(|&b| char::from(b)).collect(),
    })
}

pub fn ler_ini(texto: &str) -> Ini {
    let mut ini: Ini = HashMap::new();
    let mut secao: Option<String> = None;
    for linha in texto.lines() {
        let t = linha.trim();
        if t.is_empty() || t.starts_with('#') || t.starts_with(';') {
            continue;
        }
        if let Some(nome) = t.strip_prefix('[').and_then(|r| r.strip_suffix(']')) {
            let nome = nome.trim().to_uppercase();
            ini.entry(nome.clone()).or_default();
            secao = Some(nome);
            continue;
        }
        if let (Some(s), Some((k, v))) = (&secao, t.split_once(['=', ':'])) {
            ini.get_mut(s)
                .unwrap()
                .insert(k.trim().to_lowercase(), v.trim().to_owned());
        }
    }
    ini
}

/// Como `configparser.getboolean`.
fn booleano(v: &str, chave: &str) -> Result<bool> {
    match v.trim().to_lowercase().as_str() {
        "1" | "yes" | "true" | "on" => Ok(true),
        "0" | "no" | "false" | "off" => Ok(false),
        _ => bail!("valor inválido para {chave}: '{v}' (use True ou False)"),
    }
}

/// Minúsculas e sem acento, para comparar "Máximo" com "maximo".
fn normalizar(s: &str) -> String {
    s.trim()
        .to_lowercase()
        .chars()
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            outro => outro,
        })
        .collect()
}

/// `Modo=Leve|Normal|Máximo`; qualquer outro valor cai em Normal (igual ao Python).
pub fn ler_modo(v: &str) -> Modo {
    let n = normalizar(v);
    if n.starts_with("lev") {
        Modo::Leve
    } else if n.starts_with("max") {
        Modo::Maximo
    } else {
        Modo::Normal
    }
}

fn ler_modelo(v: &str) -> Modelo {
    match normalizar(v).as_str() {
        "best" => Modelo::Best,
        "fast" => Modelo::Fast,
        _ => Modelo::Auto,
    }
}

/// Caminho do config: absoluto é usado como está; nome de pasta é relativo à base
/// (a pasta do exe; no Python, a pasta acima de `Scripts`).
pub fn resolver_caminho(base: &Path, valor: &str) -> PathBuf {
    let p = Path::new(valor.trim());
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        base.join(p)
    }
}

impl Config {
    pub fn arquivo(base: &Path) -> PathBuf {
        base.join("Config").join("config.ini")
    }

    pub fn carregar(base: &Path) -> Result<Self> {
        let caminho = Self::arquivo(base);
        let texto = ler_texto(&caminho).with_context(|| {
            format!(
                "arquivo de configuração não encontrado em: {}",
                caminho.display()
            )
        })?;
        Self::de_texto(base, &texto)
    }

    pub fn de_texto(base: &Path, texto: &str) -> Result<Self> {
        let ini = ler_ini(texto);
        let geral = ini
            .get("GERAL")
            .context("seção [GERAL] não encontrada no config.ini")?;
        // Chave que falta usa o valor do config.padrao.ini (antes era erro e o
        // programa nem abria a fila). Python exigia todas.
        let padrao = ler_ini(PADRAO);
        let obrig = |k: &str| -> Result<String> {
            geral
                .get(&k.to_lowercase())
                .or_else(|| padrao.get("GERAL").and_then(|g| g.get(&k.to_lowercase())))
                .cloned()
                .with_context(|| format!("chave {k} não encontrada em [GERAL]"))
        };
        let opc = |secao: &str, k: &str| {
            ini.get(secao)
                .and_then(|s| s.get(&k.to_lowercase()))
                .cloned()
        };
        let bool_opc = |k: &str| -> Result<bool> {
            match opc("GERAL", k) {
                Some(v) => booleano(&v, k),
                None => Ok(false),
            }
        };

        let jobs = obrig("Jobs")?;
        let jobs = if jobs.trim().is_empty() {
            0
        } else {
            jobs.trim()
                .parse()
                .with_context(|| format!("Jobs inválido: '{jobs}'"))?
        };
        let max_tentativas = match opc("GERAL", "MaxTentativas") {
            Some(v) => v
                .trim()
                .parse()
                .with_context(|| format!("MaxTentativas inválido: '{v}'"))?,
            None => 3,
        };

        Ok(Self {
            entrada: resolver_caminho(base, &obrig("Entrada")?),
            saida: resolver_caminho(base, &obrig("Saida")?),
            backup: resolver_caminho(
                base,
                &opc("GERAL", "Backup").unwrap_or_else(|| "Backup".into()),
            ),
            idioma: obrig("Idioma")?,
            jobs,
            pdfa: obrig("OutputType")?.trim().eq_ignore_ascii_case("pdfa"),
            redo_ocr: bool_opc("RedoOCR")?,
            somente_pdfa: bool_opc("SomentePdfa")?,
            remover_pdfa: bool_opc("RemoverPdfa")?,
            max_tentativas,
            manter_data: match opc("GERAL", "ManterData") {
                Some(v) => booleano(&v, "ManterData")?,
                None => true,
            },
            modo: ler_modo(&opc("PERFORMANCE", "Modo").unwrap_or_default()),
            modelo: ler_modelo(&opc("PERFORMANCE", "Modelo").unwrap_or_default()),
        })
    }
}

/// Atualiza pares (seção, chave) -> valor preservando comentários e formatação.
/// Chaves e seções ausentes são criadas no fim. Porte de `_atualizar_config_arquivo`.
pub fn atualizar_arquivo(caminho: &Path, valores: &[(&str, &str, &str)]) -> Result<()> {
    // arquivo que não existe (ou ficou vazio) recomeça do padrão completo, para não
    // gravar um config.ini só com as chaves desta tela
    let texto = ler_texto(caminho)
        .ok()
        .filter(|t| t.contains('['))
        .unwrap_or_else(|| PADRAO.to_owned());
    let novo = atualizar_texto(&texto, valores);
    if let Some(p) = caminho.parent() {
        fs::create_dir_all(p)?;
    }
    fs::write(caminho, novo).with_context(|| format!("gravando {}", caminho.display()))
}

fn atualizar_texto(texto: &str, valores: &[(&str, &str, &str)]) -> String {
    // pendentes: (SEÇÃO, chave minúscula, chave original, valor)
    let mut pendentes: Vec<(String, String, String, String)> = valores
        .iter()
        .map(|(s, k, v)| {
            (
                s.to_uppercase(),
                k.to_lowercase(),
                k.to_string(),
                v.to_string(),
            )
        })
        .collect();
    // o config do Windows usa CRLF; linhas novas seguem o que o arquivo já usa
    let fim_padrao = if texto.contains("\r\n") { "\r\n" } else { "\n" };
    let mut secao: Option<String> = None;
    let mut linhas: Vec<String> = Vec::new();
    // seção -> índice da última linha não vazia dela (onde entram as chaves novas)
    let mut ultima_da_secao: Vec<(String, usize)> = Vec::new();

    for linha in texto.split_inclusive('\n') {
        let sem_fim = linha.trim_end_matches(['\n', '\r']);
        let fim = if linha.ends_with('\n') {
            &linha[sem_fim.len()..]
        } else {
            fim_padrao
        };
        let t = sem_fim.trim();
        let mut saida = linha.to_owned();
        if let Some(nome) = t.strip_prefix('[').and_then(|r| r.strip_suffix(']')) {
            let nome = nome.trim().to_uppercase();
            ultima_da_secao.push((nome.clone(), linhas.len()));
            secao = Some(nome);
        } else if let Some(s) = &secao
            && !t.starts_with(['#', ';'])
            && let Some(pos_igual) = sem_fim.find('=')
        {
            let antes = &sem_fim[..pos_igual];
            let recuo = &antes[..antes.len() - antes.trim_start().len()];
            let nome = antes.trim();
            if !nome.is_empty()
                && let Some(i) = pendentes
                    .iter()
                    .position(|p| &p.0 == s && p.1 == nome.to_lowercase())
            {
                let (_, _, _, valor) = pendentes.remove(i);
                // mantém o "nome =" como estava (inclusive espaços em volta do =)
                let depois = &sem_fim[pos_igual + 1..];
                let espaco = &depois[..depois.len() - depois.trim_start().len()];
                saida = format!(
                    "{recuo}{nome}{}={espaco}{valor}{fim}",
                    &antes[recuo.len() + nome.len()..]
                );
            }
        }
        if !t.is_empty()
            && let Some(ultimo) = ultima_da_secao.last_mut()
        {
            ultimo.1 = linhas.len();
        }
        linhas.push(saida);
    }
    if let Some(ultima) = linhas.last_mut()
        && !ultima.ends_with('\n')
    {
        ultima.push_str(fim_padrao);
    }

    // Chave nova de seção existente entra logo depois da última linha da seção
    // (o Python punha no fim do arquivo, o que a deixava dentro da última seção).
    // Inserimos de baixo para cima para os índices continuarem válidos.
    let mut insercoes: Vec<(usize, String)> = Vec::new();
    for (s, idx) in ultima_da_secao.iter().rev() {
        let novas: String = pendentes
            .iter()
            .filter(|p| &p.0 == s)
            .map(|p| format!("{}={}{fim_padrao}", p.2, p.3))
            .collect();
        if !novas.is_empty() && !insercoes.iter().any(|(_, n)| n == s) {
            insercoes.push((*idx, s.clone()));
            linhas.insert(idx + 1, novas);
        }
    }
    pendentes.retain(|p| !insercoes.iter().any(|(_, s)| s == &p.0));

    // seções que não existem vão para o fim
    let mut out: String = linhas.concat();
    let mut ordem: Vec<String> = Vec::new();
    for p in &pendentes {
        if !ordem.contains(&p.0) {
            ordem.push(p.0.clone());
        }
    }
    for s in ordem {
        out.push_str(&format!("{fim_padrao}[{s}]{fim_padrao}"));
        for p in pendentes.iter().filter(|p| p.0 == s) {
            out.push_str(&format!("{}={}{fim_padrao}", p.2, p.3));
        }
    }
    out
}

#[cfg(test)]
mod testes {

    #[test]
    fn config_padrao_da_distribuicao_carrega() {
        let texto = include_str!("../../../assets/config.padrao.ini");
        let c = Config::de_texto(Path::new("C:/OCR"), texto).unwrap();
        assert_eq!((c.jobs, c.modo, c.modelo), (0, Modo::Normal, Modelo::Auto));
        assert!(c.pdfa && !c.redo_ocr && !c.somente_pdfa && !c.remover_pdfa);
        assert_eq!(c.max_tentativas, 3);
        assert!(c.entrada.ends_with("Entrada") && c.backup.ends_with("Backup"));
    }

    use super::*;

    const ORIGINAL: &str = include_str!("../tests/dados/config.ini");

    #[test]
    fn le_o_config_ini_atual() {
        let base = Path::new("/app");
        let c = Config::de_texto(base, ORIGINAL).unwrap();
        assert_eq!(c.entrada, base.join("Entrada"));
        assert_eq!(c.saida, base.join("Saida"));
        assert_eq!(c.backup, base.join("Backup"));
        assert_eq!(c.idioma, "por");
        assert_eq!(c.jobs, 4);
        assert!(c.pdfa && !c.redo_ocr && !c.somente_pdfa && !c.remover_pdfa);
        assert_eq!(c.max_tentativas, 3);
        assert_eq!(c.modo, Modo::Normal);
        assert_eq!(c.modelo, Modelo::Auto);
    }

    #[test]
    fn modo_sem_acento_e_desconhecido_cai_em_normal() {
        assert_eq!(ler_modo("Máximo"), Modo::Maximo);
        assert_eq!(ler_modo(" MAXIMO "), Modo::Maximo);
        assert_eq!(ler_modo("leve"), Modo::Leve);
        assert_eq!(ler_modo("turbo"), Modo::Normal);
        assert_eq!(ler_modo(""), Modo::Normal);
    }

    #[test]
    fn booleanos_como_configparser() {
        assert!(
            booleano("True", "x").unwrap()
                && booleano("yes", "x").unwrap()
                && booleano("1", "x").unwrap()
        );
        assert!(!booleano("off", "x").unwrap());
        assert!(booleano("talvez", "x").is_err());
    }

    #[test]
    fn caminho_absoluto_e_relativo() {
        let base = Path::new("/app");
        assert_eq!(resolver_caminho(base, "Entrada"), base.join("Entrada"));
        let abs = if cfg!(windows) { r"C:\Dados" } else { "/dados" };
        assert_eq!(resolver_caminho(base, abs), PathBuf::from(abs));
    }

    #[test]
    fn faltando_secao_geral_da_erro_claro() {
        let e = Config::de_texto(Path::new("/"), "[OUTRA]\nx=1\n").unwrap_err();
        assert!(e.to_string().contains("[GERAL]"));
    }

    #[test]
    fn edicao_preserva_comentarios_e_cria_chave_nova() {
        let novo = atualizar_texto(
            ORIGINAL,
            &[
                ("GERAL", "Jobs", "8"),
                ("PERFORMANCE", "Modo", "Leve"),
                ("PERFORMANCE", "Modelo", "Fast"),
            ],
        );
        assert!(novo.contains("Jobs=8\r\n"), "mantém o CRLF do Windows");
        assert!(novo.contains("# Opções: Leve, Normal, Máximo\r\nModo=Leve\r\n"));
        assert!(
            novo.contains("#pdfa ou pdf\r\nOutputType=pdfa\r\n"),
            "comentários mantidos"
        );
        // chave que não existia entra no fim da própria seção, não no fim do arquivo
        assert!(novo.contains("Modo=Leve\r\nModelo=Fast\r\n\r\n[ONLINE]"));
        assert!(
            !novo.replace("\r\n", "").contains('\n'),
            "nenhuma linha só com LF"
        );
        let c = Config::de_texto(Path::new("/"), &novo).unwrap();
        assert_eq!((c.jobs, c.modo, c.modelo), (8, Modo::Leve, Modelo::Fast));
        // só as linhas alteradas mudam
        let diferentes = ORIGINAL
            .lines()
            .zip(novo.lines())
            .take(26)
            .filter(|(a, b)| a != b)
            .count();
        assert_eq!(diferentes, 2);
        assert_eq!(novo.lines().count(), ORIGINAL.lines().count() + 1);
    }

    #[test]
    fn edicao_cria_secao_ausente_e_mantem_espacos_em_volta_do_igual() {
        let novo = atualizar_texto(
            "[GERAL]\n  Jobs = 4\n",
            &[("GERAL", "jobs", "2"), ("NOVA", "X", "1")],
        );
        assert_eq!(novo, "[GERAL]\n  Jobs = 2\n\n[NOVA]\nX=1\n");
        let novo = atualizar_texto("[A]\nx=1\n\n[B]\ny=2", &[("a", "z", "3")]);
        assert_eq!(novo, "[A]\nx=1\nz=3\n\n[B]\ny=2\n");
    }

    #[test]
    fn aceita_ansi_chave_faltando_e_recria_do_padrao() {
        let base = std::env::temp_dir().join(format!("ocrpdfa-cfg-ansi-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("Config")).unwrap();
        // Windows-1252: "Digitalizações" com ç=0xE7 e õ=0xF5; sem Jobs, Idioma e OutputType
        let mut ini = b"[GERAL]\r\nEntrada=C:\\Digitaliza".to_vec();
        ini.extend([0xE7, 0xF5]);
        ini.extend(b"es\r\nSaida=Saida\r\n[PERFORMANCE]\r\nModo=Normal\r\n");
        fs::write(Config::arquivo(&base), &ini).unwrap();
        let c = Config::carregar(&base).unwrap();
        assert!(
            c.entrada.to_string_lossy().ends_with("Digitalizações"),
            "{:?}",
            c.entrada
        );
        assert_eq!((c.jobs, c.idioma.as_str(), c.pdfa), (0, "por", true));

        // sem arquivo: a tela de configurações grava o padrão completo + o valor novo
        fs::remove_file(Config::arquivo(&base)).unwrap();
        atualizar_arquivo(&Config::arquivo(&base), &[("GERAL", "Entrada", "X")]).unwrap();
        let c = Config::carregar(&base).unwrap();
        assert!(c.entrada.ends_with("X") && c.saida.ends_with("Saida"));
        fs::remove_dir_all(&base).unwrap();
    }
}
