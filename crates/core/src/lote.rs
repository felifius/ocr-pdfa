//! Processamento em lote da Entrada, com as regras do `processar.py`:
//! varredura, decisão pelo estado.json, menores primeiro, prioridade
//! RemoverPdfa > SomentePdfa > OCR, estado/relatório/log, e backup no sucesso.
//!
//! O trabalho de cada arquivo (pdfium + Tesseract) entra como função, para o lote
//! poder ser testado sem eles e reaproveitado pela GUI na Fase 5.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use anyhow::Result;
use serde_json::json;

use crate::config::Config;
use crate::estado::{Estado, Motivo};
use crate::fileops;
use crate::log::Logger;
use crate::relatorio::Relatorio;
use crate::scan::{self, ArquivoPdf};

/// Pastas e arquivos fixos (`paths.py`), relativos à pasta do programa.
#[derive(Debug, Clone)]
pub struct Pastas {
    pub entrada: PathBuf,
    pub saida: PathBuf,
    pub backup: PathBuf,
    pub logs: PathBuf,
    pub relatorios: PathBuf,
}

impl Pastas {
    /// As chaves `Logs` e `Temp` do config não são usadas (igual ao Python).
    pub fn new(base: &Path, cfg: &Config) -> Self {
        Self {
            entrada: cfg.entrada.clone(),
            saida: cfg.saida.clone(),
            backup: cfg.backup.clone(),
            logs: base.join("Logs"),
            relatorios: base.join("Relatorios"),
        }
    }

    /// Cria Logs, Relatorios e Backup (o `paths.py` fazia isso ao importar).
    pub fn criar(&self) -> Result<()> {
        for p in [&self.logs, &self.relatorios, &self.backup] {
            std::fs::create_dir_all(p)?;
        }
        Ok(())
    }

    pub fn estado(&self) -> PathBuf {
        self.logs.join("estado.json")
    }
    pub fn log(&self) -> PathBuf {
        self.logs.join("processamento.log")
    }
    pub fn csv(&self) -> PathBuf {
        self.relatorios.join("relatorio.csv")
    }
    pub fn xlsx(&self) -> PathBuf {
        self.relatorios.join("relatorio_paginas.xlsx")
    }
}

/// O que fazer com cada arquivo. RemoverPdfa tem prioridade sobre SomentePdfa.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Acao {
    RemoverPdfa,
    SomentePdfa,
    Ocr,
}

impl Acao {
    pub fn do_config(cfg: &Config) -> Self {
        if cfg.remover_pdfa {
            Acao::RemoverPdfa
        } else if cfg.somente_pdfa {
            Acao::SomentePdfa
        } else {
            Acao::Ocr
        }
    }

    /// (log de sucesso, log de falha, marca de sucesso na tela, marca de falha)
    fn textos(self) -> (&'static str, &'static str, &'static str, &'static str) {
        match self {
            Acao::RemoverPdfa => (
                "Marcação PDF/A removida",
                "Falha ao remover PDF/A",
                "OK - PDF/A removido",
                "ERRO - remover PDF/A",
            ),
            Acao::SomentePdfa => (
                "Convertido para PDF/A (sem OCR)",
                "Falha na conversão para PDF/A",
                "OK - PDF/A",
                "ERRO - PDF/A",
            ),
            Acao::Ocr => (
                "Processado com sucesso (local)",
                "Falha no OCR local",
                "OK",
                "ERRO",
            ),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Item {
    pub arquivo: ArquivoPdf,
    pub paginas: usize,
    pub processa: bool,
}

impl Item {
    /// Chave no estado.json: o caminho na Entrada, como texto.
    pub fn chave(&self) -> String {
        self.arquivo.origem.to_string_lossy().into_owned()
    }
}

#[derive(Debug, Clone, Default)]
pub struct Plano {
    /// Em ordem de processamento (menos páginas primeiro).
    pub itens: Vec<Item>,
    pub paginas_encontradas: usize,
    pub arquivos_a_processar: usize,
    pub paginas_a_processar: usize,
}

/// Varre a Entrada e decide, uma vez só, o que será processado (o total de páginas
/// para o progresso conta só esses). `contar` devolve as páginas de um PDF;
/// se não abrir, conta 1 (como o Python).
pub fn planejar(
    cfg: &Config,
    pastas: &Pastas,
    estado: &Estado,
    contar: &dyn Fn(&Path) -> Option<usize>,
) -> Plano {
    let mut plano = Plano::default();
    for arquivo in scan::listar_pdfs(&pastas.entrada, &pastas.saida) {
        let paginas = contar(&arquivo.origem).unwrap_or(1);
        let chave = arquivo.origem.to_string_lossy();
        let processa = cfg.redo_ocr
            || estado
                .decidir(&chave, &arquivo.destino, cfg.max_tentativas)
                .0;
        plano.paginas_encontradas += paginas;
        if processa {
            plano.arquivos_a_processar += 1;
            plano.paginas_a_processar += paginas;
        }
        plano.itens.push(Item {
            arquivo,
            paginas,
            processa,
        });
    }
    plano.itens.sort_by_key(|i| i.paginas); // estável: empate mantém a ordem do caminho
    plano
}

/// O que o processamento de um arquivo devolve quando dá certo.
#[derive(Debug, Default)]
pub struct ResultadoArquivo {
    /// Avisos que não impedem a gravação (ex.: conformidade PDF/A).
    pub avisos: Vec<String>,
    /// Só informação, não pede ação (ex.: página refeita com o Tesseract).
    pub notas: Vec<String>,
    /// Páginas que ficaram sem camada de texto: (número começando em 1, erro).
    pub erros_pagina: Vec<(usize, String)>,
}

/// Progresso para a tela (CLI agora, GUI na Fase 5). `i` começa em 1.
#[derive(Debug)]
pub enum Evento<'a> {
    Ignorado {
        i: usize,
        n: usize,
        item: &'a Item,
        motivo: Motivo,
    },
    ReprocessarSemSaida {
        i: usize,
        n: usize,
        item: &'a Item,
    },
    Iniciando {
        i: usize,
        n: usize,
        item: &'a Item,
    },
    Pagina {
        feitas_lote: usize,
        total_lote: usize,
    },
    /// Páginas prontas de um arquivo (para a barra de cada linha na tela).
    ProgressoArquivo {
        item: &'a Item,
        feitas: usize,
        total: usize,
    },
    Concluido {
        item: &'a Item,
        /// Caminho final da saída (com `_CONFERIR` quando há o que conferir).
        saida: &'a Path,
        marca: &'static str,
        resultado: &'a ResultadoArquivo,
    },
    Falhou {
        item: &'a Item,
        marca: &'static str,
        erro: &'a str,
    },
    Backup {
        item: &'a Item,
        destino: Option<&'a Path>,
    },
    Aviso(String),
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Totais {
    pub processados: usize,
    pub reprocessados: usize,
    pub ignorados: usize,
    pub erros: usize,
}

/// Função que processa um arquivo: recebe o item, a ação e um callback de
/// progresso `(páginas feitas, total)` do arquivo.
pub type Processador<'p> =
    dyn FnMut(&Item, Acao, &mut dyn FnMut(usize, usize)) -> Result<ResultadoArquivo> + 'p;

pub struct Contexto<'c> {
    pub cfg: &'c Config,
    pub pastas: &'c Pastas,
    pub estado: &'c mut Estado,
    pub logger: &'c Logger,
    pub relatorio: &'c Relatorio,
}

/// Escritor único do lote: só ele mexe no estado.json, no relatório e no log.
/// O executor sequencial e o paralelo (`paralelo.rs`) chamam os mesmos passos.
pub struct Registro<'c> {
    cfg: &'c Config,
    pastas: &'c Pastas,
    estado: &'c mut Estado,
    logger: &'c Logger,
    relatorio: &'c Relatorio,
    acao: Acao,
    inicio: Instant,
    pub totais: Totais,
}

impl<'c> Registro<'c> {
    pub fn new(ctx: Contexto<'c>) -> Self {
        Self {
            acao: Acao::do_config(ctx.cfg),
            cfg: ctx.cfg,
            pastas: ctx.pastas,
            estado: ctx.estado,
            logger: ctx.logger,
            relatorio: ctx.relatorio,
            inicio: Instant::now(),
            totais: Totais::default(),
        }
    }

    pub fn acao(&self) -> Acao {
        self.acao
    }

    /// Arquivo que o plano decidiu não processar.
    pub fn ignorar(&mut self, i: usize, n: usize, item: &Item, eventos: &mut dyn FnMut(Evento)) {
        let chave = item.chave();
        let (_, motivo) =
            self.estado
                .decidir(&chave, &item.arquivo.destino, self.cfg.max_tentativas);
        eventos(Evento::Ignorado { i, n, item, motivo });
        self.logger.info(
            "Arquivo ignorado",
            Some(json!({"arquivo": chave, "motivo": motivo.rotulo()})),
        );
        self.totais.ignorados += 1;
    }

    /// Começo de um arquivo: estado PROCESSANDO e log com o motivo.
    pub fn iniciar(&mut self, i: usize, n: usize, item: &Item, eventos: &mut dyn FnMut(Evento)) {
        let chave = item.chave();
        let (_, motivo) =
            self.estado
                .decidir(&chave, &item.arquivo.destino, self.cfg.max_tentativas);
        if motivo == Motivo::ReprocessarSemSaida {
            eventos(Evento::ReprocessarSemSaida { i, n, item });
            self.logger.info(
                "Reprocessamento por ausência de saída",
                Some(json!({"arquivo": chave})),
            );
            self.totais.reprocessados += 1;
        }
        if let Err(e) = self.estado.iniciar(&chave) {
            eventos(Evento::Aviso(format!("{e:#}")));
        }
        self.logger.info(
            "Iniciando processamento",
            Some(json!({"arquivo": chave, "motivo": motivo.rotulo()})),
        );
        eventos(Evento::Iniciando { i, n, item });
    }

    /// Fim de um arquivo: estado, relatório, log e, no sucesso, backup.
    pub fn concluir(
        &mut self,
        item: &Item,
        resultado: Result<ResultadoArquivo>,
        tempo: f64,
        eventos: &mut dyn FnMut(Evento),
    ) {
        let (log_ok, log_erro, marca_ok, marca_erro) = self.acao.textos();
        let chave = item.chave();
        let origem = &item.arquivo.origem;
        let destino = &item.arquivo.destino;
        match resultado {
            Ok(r) => {
                let conferir = !r.erros_pagina.is_empty() || !r.avisos.is_empty();
                let destino = &fileops::nomear_saida(destino, conferir).unwrap_or_else(|e| {
                    eventos(Evento::Aviso(format!("{e:#}")));
                    destino.clone()
                });
                if let Err(e) = self.estado.marcar_ok(&chave) {
                    eventos(Evento::Aviso(format!("{e:#}")));
                }
                // página que falhou fica sem texto, mas o arquivo é gravado: OK com a
                // lista no campo "erro" do relatório
                let erro_rel = r
                    .erros_pagina
                    .iter()
                    .map(|(p, e)| format!("página {p}: {e}"))
                    .collect::<Vec<_>>()
                    .join("; ");
                if let Err(e) = self
                    .relatorio
                    .adicionar(origem, "OK", tempo, &erro_rel, destino)
                {
                    eventos(Evento::Aviso(format!("{e:#}")));
                }
                let mut dados = json!({"arquivo": chave, "saida": destino.to_string_lossy()});
                if !r.erros_pagina.is_empty() {
                    dados["paginas_com_erro"] = json!(erro_rel);
                }
                if !r.avisos.is_empty() {
                    dados["avisos"] = json!(r.avisos);
                }
                if !r.notas.is_empty() {
                    dados["notas"] = json!(r.notas);
                }
                self.logger.ok(log_ok, Some(dados));
                eventos(Evento::Concluido {
                    item,
                    saida: destino,
                    marca: marca_ok,
                    resultado: &r,
                });

                if self.cfg.manter_data
                    && let Err(e) = fileops::copiar_data(origem, destino)
                {
                    eventos(Evento::Aviso(format!("{e:#}")));
                }
                match fileops::mover_para_backup(origem, &self.pastas.entrada, &self.pastas.backup)
                {
                    Ok(b) => {
                        self.logger.ok(
                            "Arquivo movido para backup",
                            Some(json!({"arquivo": chave, "backup": b.to_string_lossy()})),
                        );
                        eventos(Evento::Backup {
                            item,
                            destino: Some(&b),
                        });
                    }
                    Err(e) => {
                        self.logger.erro(
                            "Falha ao mover para backup",
                            Some(json!({"arquivo": chave, "erro": format!("{e:#}")})),
                        );
                        eventos(Evento::Backup {
                            item,
                            destino: None,
                        });
                    }
                }
                self.totais.processados += 1;
            }
            Err(e) => {
                let erro = format!("{e:#}");
                if let Err(e) = self.estado.marcar_erro(&chave) {
                    eventos(Evento::Aviso(format!("{e:#}")));
                }
                if let Err(e) = self
                    .relatorio
                    .adicionar(origem, "ERRO", tempo, &erro, destino)
                {
                    eventos(Evento::Aviso(format!("{e:#}")));
                }
                self.logger
                    .erro(log_erro, Some(json!({"arquivo": chave, "erro": erro})));
                eventos(Evento::Falhou {
                    item,
                    marca: marca_erro,
                    erro: &erro,
                });
                self.totais.erros += 1;
            }
        }
    }

    /// Log final; devolve os totais.
    pub fn finalizar(self, cancelado: bool) -> Totais {
        let t = self.totais;
        let mut dados = json!({
            "processados": t.processados,
            "reprocessados": t.reprocessados,
            "ignorados": t.ignorados,
            "erros": t.erros,
            "tempo_segundos": self.inicio.elapsed().as_secs_f64(),
        });
        if cancelado {
            dados["cancelado"] = json!(true);
        }
        self.logger.info("Processamento finalizado", Some(dados));
        t
    }
}

/// Executa o plano um arquivo por vez (Somente/Remover PDF/A e testes).
/// Erro num arquivo não para o lote.
/// `cancelar` é conferido antes de cada arquivo (o que está em andamento termina).
pub fn executar(
    ctx: Contexto,
    plano: &Plano,
    processar: &mut Processador,
    cancelar: &AtomicBool,
    eventos: &mut dyn FnMut(Evento),
) -> (Totais, bool) {
    let mut reg = Registro::new(ctx);
    let acao = reg.acao();
    let n = plano.itens.len();
    let mut paginas_feitas = 0;
    let mut cancelado = false;
    for (idx, item) in plano.itens.iter().enumerate() {
        let i = idx + 1;
        if item.processa && cancelar.load(Ordering::Relaxed) {
            cancelado = true;
            break;
        }
        if !item.processa {
            reg.ignorar(i, n, item, eventos);
            continue;
        }
        reg.iniciar(i, n, item, eventos);
        let inicio_pdf = Instant::now();
        let base = paginas_feitas;
        let total_lote = plano.paginas_a_processar;
        let resultado = processar(item, acao, &mut |feitas, _total| {
            eventos(Evento::Pagina {
                feitas_lote: base + feitas.min(item.paginas),
                total_lote,
            });
        });
        paginas_feitas = base + item.paginas;
        eventos(Evento::Pagina {
            feitas_lote: paginas_feitas,
            total_lote,
        });
        reg.concluir(item, resultado, inicio_pdf.elapsed().as_secs_f64(), eventos);
    }
    (reg.finalizar(cancelado), cancelado)
}

/// Velocidade (páginas por minuto) e tempo restante estimado (segundos), a partir
/// do tempo decorrido e das páginas feitas.
pub fn ritmo(decorrido_s: f64, feitas: usize, total: usize) -> (f64, Option<f64>) {
    if feitas == 0 || decorrido_s <= 0.0 {
        return (0.0, None);
    }
    let por_pagina = decorrido_s / feitas as f64;
    let resto = (total > feitas).then(|| por_pagina * (total - feitas) as f64);
    (60.0 / por_pagina, resto)
}

/// "X h YY min" / "X min YY s" / "X s" (`formatar_tempo`).
pub fn formatar_tempo(segundos: f64) -> String {
    let s = segundos.max(0.0) as u64;
    let (h, m, s) = (s / 3600, (s % 3600) / 60, s % 60);
    if h > 0 {
        format!("{h} h {m:02} min")
    } else if m > 0 {
        format!("{m} min {s:02} s")
    } else {
        format!("{s} s")
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    use crate::estado;
    use std::fs;

    fn cfg(base: &Path, extra: &str) -> Config {
        let texto = format!(
            "[GERAL]\nEntrada=Entrada\nSaida=Saida\nIdioma=por\nJobs=1\nOutputType=pdfa\n{extra}\n"
        );
        Config::de_texto(base, &texto).unwrap()
    }

    struct Ambiente {
        base: PathBuf,
        pastas: Pastas,
    }

    fn ambiente(nome: &str, cfg_extra: &str) -> (Ambiente, Config) {
        let base = std::env::temp_dir().join(format!("ocrpdfa-lote-{nome}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let c = cfg(&base, cfg_extra);
        let pastas = Pastas::new(&base, &c);
        pastas.criar().unwrap();
        (Ambiente { base, pastas }, c)
    }

    /// Conta "páginas" pelo tamanho do arquivo (1 byte = 1 página) e falha em "ruim".
    fn contar(p: &Path) -> Option<usize> {
        fs::read(p).ok().map(|b| b.len())
    }

    fn rodar(a: &Ambiente, c: &Config, processar: &mut Processador) -> (Totais, Vec<String>) {
        let (mut est, _) = Estado::abrir(&a.pastas.estado()).unwrap();
        let logger = Logger::new(&a.pastas.log());
        let rel = Relatorio::new(&a.pastas.csv(), &a.pastas.xlsx()).unwrap();
        let plano = planejar(c, &a.pastas, &est, &contar);
        let mut tela = Vec::new();
        let ctx = Contexto {
            cfg: c,
            pastas: &a.pastas,
            estado: &mut est,
            logger: &logger,
            relatorio: &rel,
        };
        let (t, _) = executar(
            ctx,
            &plano,
            processar,
            &AtomicBool::new(false),
            &mut |e| match e {
                Evento::Iniciando { item, .. } => {
                    tela.push(format!("ini {}", item.arquivo.relativo.display()))
                }
                Evento::Ignorado { item, motivo, .. } => tela.push(format!(
                    "ign {} {}",
                    item.arquivo.relativo.display(),
                    motivo.rotulo()
                )),
                Evento::Falhou { erro, .. } => tela.push(format!("erro {erro}")),
                _ => {}
            },
        );
        (t, tela)
    }

    /// Processador falso: copia a entrada para a saída; falha se o nome tiver "ruim".
    fn copiar(
        item: &Item,
        _acao: Acao,
        prog: &mut dyn FnMut(usize, usize),
    ) -> Result<ResultadoArquivo> {
        if item.arquivo.relativo.to_string_lossy().contains("ruim") {
            anyhow::bail!("PDF inválido");
        }
        fs::create_dir_all(item.arquivo.destino.parent().unwrap())?;
        // read+write, não fs::copy: no Windows o copy mantém a data do original e o
        // teste do ManterData=False passaria a falhar
        fs::write(&item.arquivo.destino, fs::read(&item.arquivo.origem)?)?;
        prog(item.paginas, item.paginas);
        Ok(ResultadoArquivo::default())
    }

    #[test]
    fn saida_fica_com_a_data_do_original() {
        let antiga =
            std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_000);
        for (extra, mantem) in [("", true), ("ManterData=False", false)] {
            let (a, c) = ambiente(&format!("data{mantem}"), extra);
            let origem = a.pastas.entrada.join("velho.pdf");
            fs::create_dir_all(&a.pastas.entrada).unwrap();
            fs::write(&origem, b"12").unwrap();
            fs::File::options()
                .write(true)
                .open(&origem)
                .unwrap()
                .set_modified(antiga)
                .unwrap();
            rodar(&a, &c, &mut copiar);
            let data = fs::metadata(a.pastas.saida.join("velho.pdf"))
                .unwrap()
                .modified()
                .unwrap();
            assert_eq!(data == antiga, mantem, "ManterData={mantem}");
            fs::remove_dir_all(&a.base).ok();
        }
    }

    #[test]
    fn saida_com_aviso_ganha_sufixo_conferir_sem_duplicar() {
        let antiga =
            std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_000);
        let (a, c) = ambiente("conferir", "");
        let origem = a.pastas.entrada.join("x.pdf");
        let (limpa, marcada) = (
            a.pastas.saida.join("x.pdf"),
            a.pastas.saida.join("x_CONFERIR.pdf"),
        );
        let voltar = || {
            fs::create_dir_all(&a.pastas.entrada).unwrap();
            fs::write(&origem, b"12").unwrap();
            let f = fs::File::options().write(true).open(&origem).unwrap();
            f.set_modified(antiga).unwrap();
        };
        let mut com_aviso = |item: &Item, acao: Acao, p: &mut dyn FnMut(usize, usize)| {
            copiar(item, acao, p)?;
            Ok(ResultadoArquivo {
                avisos: vec!["fonte não incorporada".into()],
                ..Default::default()
            })
        };

        voltar();
        rodar(&a, &c, &mut com_aviso);
        assert!(marcada.is_file() && !limpa.exists());
        let data = fs::metadata(&marcada).unwrap().modified().unwrap();
        assert_eq!(data, antiga, "ManterData vale para a saída renomeada");
        assert!(
            fs::read_to_string(a.pastas.csv())
                .unwrap()
                .contains("x_CONFERIR.pdf")
        );

        // saída _CONFERIR conta como existente: ignorado, não refaz
        voltar();
        let (t, _) = rodar(&a, &c, &mut com_aviso);
        assert_eq!((t.ignorados, t.processados), (1, 0));
        assert_eq!(fileops::saida_existente(&limpa), marcada);

        // RedoOCR sem aviso: fica só a saída limpa; com aviso de novo: só a _CONFERIR
        let redo = cfg(&a.base, "RedoOCR=True");
        rodar(&a, &redo, &mut copiar);
        assert!(limpa.is_file() && !marcada.exists());
        voltar();
        rodar(&a, &redo, &mut com_aviso);
        assert!(marcada.is_file() && !limpa.exists());
        fs::remove_dir_all(&a.base).unwrap();
    }

    #[test]
    fn lote_completo_com_retomada_backup_e_tentativas() {
        let (a, c) = ambiente("completo", "MaxTentativas=2");
        let e = &a.pastas.entrada;
        fs::create_dir_all(e.join("sub")).unwrap();
        fs::write(e.join("grande.pdf"), b"12345").unwrap();
        fs::write(e.join("sub/pequeno.pdf"), b"1").unwrap();
        fs::write(e.join("ruim.pdf"), b"123").unwrap();

        // 1ª rodada: menores primeiro; ruim falha; os bons vão para o backup
        let (t, tela) = rodar(&a, &c, &mut copiar);
        assert_eq!(
            t,
            Totais {
                processados: 2,
                erros: 1,
                ..Default::default()
            }
        );
        assert_eq!(
            tela,
            [
                "ini sub/pequeno.pdf".replace('/', std::path::MAIN_SEPARATOR_STR),
                "ini ruim.pdf".into(),
                "erro PDF inválido".into(),
                "ini grande.pdf".into()
            ]
        );
        assert!(a.pastas.saida.join("sub/pequeno.pdf").is_file());
        assert!(a.pastas.backup.join("sub/pequeno.pdf").is_file() && !e.join("sub").exists());
        assert!(e.join("ruim.pdf").is_file(), "o que falhou fica na Entrada");

        let (est, _) = Estado::abrir(&a.pastas.estado()).unwrap();
        let ruim = e.join("ruim.pdf").to_string_lossy().into_owned();
        assert_eq!(
            (est.status(&ruim), est.tentativas(&ruim)),
            (estado::ERRO, 1)
        );

        // 2ª: ruim tenta de novo (2ª falha); 3ª: ignorado por MaxTentativas
        rodar(&a, &c, &mut copiar);
        let (t, tela) = rodar(&a, &c, &mut copiar);
        assert_eq!(
            t,
            Totais {
                ignorados: 1,
                ..Default::default()
            }
        );
        assert_eq!(tela, ["ign ruim.pdf IGNORADO_MAX_TENTATIVAS"]);

        // arquivo OK volta para a Entrada com a saída apagada: refaz (REPROCESSAR_SEM_SAIDA)
        fs::rename(a.pastas.backup.join("grande.pdf"), e.join("grande.pdf")).unwrap();
        fs::remove_file(a.pastas.saida.join("grande.pdf")).unwrap();
        let (t, _) = rodar(&a, &c, &mut copiar);
        assert_eq!((t.processados, t.reprocessados, t.ignorados), (1, 1, 1));

        // com a saída presente e status OK: ignorado
        fs::write(e.join("grande.pdf"), b"12345").unwrap();
        let (t, tela) = rodar(&a, &c, &mut copiar);
        assert_eq!(t.ignorados, 2);
        assert!(tela.contains(&"ign grande.pdf IGNORADO_OK".to_owned()));

        // relatório: cabeçalho + 2 OK + 2 ERRO + 1 OK da 1ª, 2ª e 4ª rodadas
        let csv = fs::read_to_string(a.pastas.csv()).unwrap();
        assert_eq!(csv.matches("\r\n").count(), 1 + 3 + 1 + 1);
        assert_eq!(csv.matches(",ERRO,").count(), 2);
        let log = fs::read_to_string(a.pastas.log()).unwrap();
        assert!(log.contains("] ERRO - Falha no OCR local\n"));
        assert!(log.contains("\"motivo\": \"IGNORADO_MAX_TENTATIVAS\""));
        assert!(log.contains("] OK - Arquivo movido para backup\n"));
        fs::remove_dir_all(&a.base).unwrap();
    }

    #[test]
    fn redo_ocr_reprocessa_tudo_e_prioridade_das_acoes() {
        let (a, c) = ambiente(
            "redo",
            "RedoOCR=True\nSomentePdfa=True\nRemoverPdfa=True\nMaxTentativas=1",
        );
        assert_eq!(Acao::do_config(&c), Acao::RemoverPdfa);
        assert_eq!(
            Acao::do_config(&cfg(&a.base, "SomentePdfa=True")),
            Acao::SomentePdfa
        );
        assert_eq!(Acao::do_config(&cfg(&a.base, "")), Acao::Ocr);

        fs::create_dir_all(&a.pastas.entrada).unwrap();
        fs::write(a.pastas.entrada.join("ruim.pdf"), b"1").unwrap();
        let mut acoes = Vec::new();
        let mut proc = |item: &Item, acao: Acao, p: &mut dyn FnMut(usize, usize)| {
            acoes.push(acao);
            copiar(item, acao, p)
        };
        rodar(&a, &c, &mut proc);
        // MaxTentativas=1 já estourou, mas RedoOCR ignora o estado
        let (t, _) = rodar(&a, &c, &mut proc);
        assert_eq!(t.erros, 1);
        assert_eq!(acoes, [Acao::RemoverPdfa, Acao::RemoverPdfa]);
        let log = fs::read_to_string(a.pastas.log()).unwrap();
        assert!(log.contains("Falha ao remover PDF/A"));
        fs::remove_dir_all(&a.base).unwrap();
    }

    #[test]
    fn erros_de_pagina_ficam_no_relatorio_com_status_ok() {
        let (a, c) = ambiente("pagina", "");
        fs::create_dir_all(&a.pastas.entrada).unwrap();
        fs::write(a.pastas.entrada.join("a.pdf"), b"12").unwrap();
        let mut proc = |item: &Item, acao: Acao, p: &mut dyn FnMut(usize, usize)| {
            copiar(item, acao, p)?;
            Ok(ResultadoArquivo {
                avisos: vec!["fonte".into()],
                erros_pagina: vec![(2, "falhou".into())],
                ..Default::default()
            })
        };
        let (t, _) = rodar(&a, &c, &mut proc);
        assert_eq!(t.processados, 1);
        let csv = fs::read_to_string(a.pastas.csv()).unwrap();
        assert!(
            csv.contains(",OK,") && csv.contains(",página 2: falhou,"),
            "{csv}"
        );
        fs::remove_dir_all(&a.base).unwrap();
    }

    #[test]
    fn tempo_formatado() {
        assert_eq!(formatar_tempo(5.9), "5 s");
        assert_eq!(formatar_tempo(65.0), "1 min 05 s");
        assert_eq!(formatar_tempo(3725.0), "1 h 02 min");
    }
}
