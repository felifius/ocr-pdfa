//! Painel de Controle do OCR PDFA v2 (egui), no lugar do `iniciar.py`.
//!
//! A tela só desenha e manda comandos; o trabalho (diagnóstico, lote, Excel) roda
//! em threads e conversa com a tela por um canal. O pdfium é carregado uma vez.

#![cfg_attr(windows, windows_subsystem = "windows")]

mod configuracoes;
mod fila;
mod recado;
mod visual;

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use eframe::egui;
use ocr_pdfa_core::config::{Config, Modo};
use ocr_pdfa_core::execucao::{self, Inicio};
use ocr_pdfa_core::fileops;
use ocr_pdfa_core::lote::{self, Evento, Pastas};
use ocr_pdfa_core::relatorio::Relatorio;
use ocr_pdfa_core::{bibliotecas, diagnostico, render, scan};
use pdfium_render::prelude::Pdfium;

use configuracoes::JanelaConfig;
use visual::rotulo;

fn main() {
    ocr_pdfa_core::sistema::reiniciar_sem_openmp();
    let base = pasta_do_programa();
    // sem console no Windows: pânico ou falha ao abrir a janela viram caixa de
    // mensagem + Logs\erro_tela.log, em vez de o programa fechar calado
    let log = base.join("Logs").join("erro_tela.log");
    let log_panico = log.clone();
    std::panic::set_hook(Box::new(move |info| {
        let bt = std::backtrace::Backtrace::force_capture();
        avisar_falha(&log_panico, &format!("{info}\n\n{bt}"));
    }));
    let opcoes = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("OCR PDFA v2")
            .with_inner_size([1180.0, 760.0])
            .with_min_inner_size([900.0, 600.0])
            .with_icon(egui::IconData {
                rgba: include_bytes!("../../../assets/icone-64.rgba").to_vec(),
                width: 64,
                height: 64,
            }),
        centered: true,
        ..Default::default()
    };
    let r = eframe::run_native(
        "OCR PDFA v2",
        opcoes,
        Box::new(move |cc| {
            visual::aplicar(&cc.egui_ctx);
            Ok(Box::new(Painel::new(base, cc.egui_ctx.clone())))
        }),
    );
    if let Err(e) = r {
        avisar_falha(
            &log,
            &format!("Não foi possível abrir a janela: {e}\n\n{e:?}"),
        );
        std::process::exit(1);
    }
}

/// Grava o erro em `Logs\erro_tela.log`, imprime no stderr e mostra uma caixa.
fn avisar_falha(log: &Path, texto: &str) {
    eprintln!("{texto}");
    ocr_pdfa_core::log::gravar_erro_execucao(log, "Erro na tela do OCR PDFA v2.", Some(texto));
    caixa_de_erro(&format!(
        "O OCR PDFA v2 encontrou um erro.\n\n{}\n\nDetalhes em: {}",
        texto.lines().next().unwrap_or_default(),
        log.display()
    ));
}

#[cfg(windows)]
fn caixa_de_erro(texto: &str) {
    rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title("OCR PDFA v2")
        .set_description(texto)
        .show();
}

#[cfg(not(windows))]
fn caixa_de_erro(_texto: &str) {}

/// A pasta do exe (onde ficam Config, Entrada, Saida...). `--pasta <dir>` troca.
fn pasta_do_programa() -> PathBuf {
    let mut args = std::env::args_os().skip(1);
    while let Some(a) = args.next() {
        if a == "--pasta"
            && let Some(p) = args.next()
        {
            return PathBuf::from(p);
        }
    }
    std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Mensagens das threads de trabalho para a tela.
enum Msg {
    Log(String),
    /// Pronto ou não, e os erros encontrados ("Pasta Saída: sem permissão...").
    Diagnostico(bool, Vec<String>),
    Inicio {
        paginas: usize,
    },
    Progresso {
        feitas: usize,
        total: usize,
    },
    ArquivoIniciado {
        nome: String,
        paginas: usize,
        destino: PathBuf,
    },
    ProgressoArquivo {
        nome: String,
        feitas: usize,
    },
    ArquivoFim {
        nome: String,
        status: Status,
        detalhes: Vec<String>,
        destino: PathBuf,
    },
    /// Aviso de um arquivo já concluído (`None` = o último que terminou).
    AvisoArquivo {
        nome: Option<String>,
        texto: String,
    },
    Fim(Result<(lote::Totais, bool), String>),
    Excel(Result<PathBuf, String>),
    /// PDFs encontrados na Entrada (antes de iniciar): (relativo, páginas, destino).
    Fila(Result<Vec<(String, usize, PathBuf)>, String>),
}

#[derive(Default)]
struct Progresso {
    feitas: usize,
    total: usize,
    inicio: Option<Instant>,
    /// Quando o lote terminou (para o ritmo do rodapé parar de cair depois).
    fim: Option<Instant>,
    arquivo: String,
}

/// Situação de cada arquivo na lista da tela.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Status {
    /// Está na Entrada, esperando o Iniciar.
    NaFila,
    Processando,
    Ok,
    /// Gravado, mas com algo a conferir (página sem texto, PDF/A com ressalva...).
    Ressalva,
    Erro,
    Ignorado,
}

struct LinhaArquivo {
    /// Caminho relativo à Entrada (também é a chave da linha).
    nome: String,
    /// Subpasta relativa à Entrada ("" = a própria Entrada), calculada uma vez.
    pasta: String,
    /// Só o nome do arquivo, para a ordenação e a linha da tabela.
    arquivo: String,
    /// `nome` em minúsculas, para a busca.
    minusculo: String,
    paginas: usize,
    feitas: usize,
    status: Status,
    detalhes: Vec<String>,
    destino: PathBuf,
}

impl LinhaArquivo {
    fn nova(nome: String, paginas: usize, status: Status, destino: PathBuf) -> Self {
        let caminho = Path::new(&nome);
        let pasta = caminho
            .parent()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        let arquivo = caminho
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| nome.clone());
        let minusculo = nome.to_lowercase();
        Self {
            nome,
            pasta,
            arquivo,
            minusculo,
            paginas,
            feitas: 0,
            status,
            detalhes: Vec::new(),
            destino,
        }
    }
}

/// Linha da fila já filtrada e agrupada: um arquivo ou o cabeçalho de uma pasta.
#[derive(Clone, Copy)]
enum Item {
    Arquivo(usize),
    /// `primeiro` = um arquivo da pasta (de onde sai o nome dela).
    Pasta {
        primeiro: usize,
        arquivos: usize,
        paginas: usize,
    },
}

/// O que a fila mostra, recalculado só quando algo muda (antes era refeito a cada
/// quadro com custo quadrático no número de pastas: ~10 s por quadro com 20 mil
/// arquivos, e a janela parava de responder).
#[derive(Default)]
struct CacheFila {
    chave: Option<(u64, Filtro, String)>,
    visiveis: Vec<Item>,
    contagem: Contagem,
    /// Arquivos em processamento agora.
    lendo: Vec<usize>,
    grupos: Vec<recado::Grupo>,
}

/// Abas do lado direito. Sem escolha da pessoa, a tela mostra a que importa no momento.
#[derive(PartialEq, Eq, Clone, Copy, Debug, Hash)]
enum Aba {
    /// Só durante o processamento.
    Agora,
    /// Só quando há erro ou aviso.
    Resolver,
    Todos,
}

/// Filtro da lista "Todos os arquivos".
#[derive(PartialEq, Eq, Clone, Copy, Debug)]
enum Filtro {
    Todos,
    Fila,
    Andamento,
    Prontos,
    Conferir,
    Erro,
    Ignorados,
}

#[derive(Default, Clone, Copy)]
struct Contagem {
    na_fila: usize,
    paginas_na_fila: usize,
    ok: usize,
    ressalvas: usize,
    erros: usize,
    ignorados: usize,
}

/// O que a frase precisa saber no fim do lote.
struct ResumoFinal {
    cancelado: bool,
    tempo: String,
    erro_fatal: Option<String>,
}

struct Execucao {
    cancelar: Arc<AtomicBool>,
    /// Quando começou: o Cancelar ignora cliques no 1º segundo (clique duplo no Iniciar).
    desde: Instant,
}

struct Painel {
    base: PathBuf,
    ctx: egui::Context,
    pdfium: Result<Arc<Pdfium>, String>,
    tx: mpsc::Sender<Msg>,
    rx: mpsc::Receiver<Msg>,
    entrada: String,
    saida: String,
    /// Log da tela em linhas (a última pode estar incompleta).
    log: VecDeque<String>,
    diagnostico: Option<bool>,
    diag_erros: Vec<String>,
    /// O que o Iniciar vai fazer (OCR, só PDF/A ou remover PDF/A), do config.ini.
    acao: lote::Acao,
    execucao: Option<Execucao>,
    progresso: Progresso,
    arquivos: Vec<LinhaArquivo>,
    /// nome → posição em `arquivos` (antes cada evento procurava na lista toda).
    indice: HashMap<String, usize>,
    /// Posições de `arquivos` ordenadas por (pasta, arquivo); refeita quando entra
    /// ou sai linha (`ordem_suja`).
    ordem: Vec<usize>,
    ordem_suja: bool,
    com_subpastas: bool,
    /// Muda a cada alteração na fila (status, linhas, pastas recolhidas).
    versao: u64,
    cache: CacheFila,
    /// Último arquivo que terminou (destino dos avisos sem nome).
    ultimo_fim: Option<usize>,
    resumo: Option<ResumoFinal>,
    mostrar_log: bool,
    aba: Option<Aba>,
    /// Últimos que terminaram, do mais novo para o mais antigo (aba "Agora").
    recentes: VecDeque<usize>,
    /// Quantas linhas mostrar em cada motivo da aba "Para resolver".
    abertos: HashMap<usize, usize>,
    /// Rolar a lista até este arquivo no próximo quadro.
    rolar_ate: Option<usize>,
    filtro: Filtro,
    busca: String,
    selecionado: Option<usize>,
    modo: Modo,
    saida_pdfa: bool,
    config: Option<JanelaConfig>,
    aviso: Option<(String, String)>,
    exportando: bool,
    fechar_ao_terminar: bool,
    /// Subpastas recolhidas na fila (clique no cabeçalho da pasta).
    recolhidas: std::collections::HashSet<String>,
    lendo_fila: bool,
    medidor: Option<Medidor>,
}

/// Teste de estresse: OCR_PDFA_MEDIR=1 imprime no stderr o tempo dos quadros.
struct Medidor {
    janela: Instant,
    quadros: u32,
    soma_ms: f64,
    max_ms: f64,
    msgs: usize,
}

impl Painel {
    fn new(base: PathBuf, ctx: egui::Context) -> Self {
        let dlls = bibliotecas::preparar(&bibliotecas::pasta_exe());
        bibliotecas::garantir_config(&base);
        let pdfium = render::carregar_pdfium(&dlls)
            .map(Arc::new)
            .map_err(|e| format!("{e:#}"));
        let (tx, rx) = mpsc::channel();
        let mut p = Self {
            base,
            ctx,
            pdfium,
            tx,
            rx,
            entrada: String::new(),
            saida: String::new(),
            log: VecDeque::from([String::new()]),
            diagnostico: None,
            diag_erros: Vec::new(),
            acao: lote::Acao::Ocr,
            execucao: None,
            progresso: Progresso::default(),
            arquivos: Vec::new(),
            indice: HashMap::new(),
            ordem: Vec::new(),
            ordem_suja: false,
            com_subpastas: false,
            versao: 0,
            cache: CacheFila::default(),
            ultimo_fim: None,
            resumo: None,
            mostrar_log: false,
            aba: None,
            recentes: VecDeque::new(),
            abertos: HashMap::new(),
            rolar_ate: None,
            filtro: Filtro::Todos,
            busca: String::new(),
            selecionado: None,
            modo: Modo::Normal,
            saida_pdfa: true,
            config: None,
            aviso: None,
            exportando: false,
            fechar_ao_terminar: false,
            recolhidas: Default::default(),
            lendo_fila: false,
            medidor: std::env::var_os("OCR_PDFA_MEDIR").map(|_| Medidor {
                janela: Instant::now(),
                quadros: 0,
                soma_ms: 0.0,
                max_ms: 0.0,
                msgs: 0,
            }),
        };
        p.ler_diretorios();
        p.rodar_diagnostico();
        p.carregar_fila();
        p
    }

    fn ler_diretorios(&mut self) {
        match Config::carregar(&self.base) {
            Ok(c) => {
                self.entrada = c.entrada.display().to_string();
                self.saida = c.saida.display().to_string();
                self.modo = c.modo;
                self.saida_pdfa = c.pdfa;
                self.acao = lote::Acao::do_config(&c);
            }
            Err(e) => {
                self.entrada = "(não configurado)".into();
                self.saida = "(não configurado)".into();
                // antes o motivo sumia; agora vai para o log, que abre sozinho
                self.escrever(&format!("\nProblema no config.ini: {e:#}\n"));
                self.mostrar_log = true;
            }
        }
    }

    /// Lê a Entrada (com subpastas) e mostra os PDFs na fila, com o número de
    /// páginas, antes de iniciar. Roda numa thread: contar páginas de muitos
    /// arquivos leva alguns segundos.
    fn carregar_fila(&mut self) {
        if self.execucao.is_some() {
            return;
        }
        let Ok(pdfium) = self.pdfium.clone() else {
            return;
        };
        self.lendo_fila = true;
        let (base, tx, ctx) = (self.base.clone(), self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let r = Config::carregar(&base)
                .map(|cfg| {
                    let pastas = Pastas::new(&base, &cfg);
                    scan::listar_pdfs(&pastas.entrada, &pastas.saida)
                        .into_iter()
                        .map(|a| {
                            let paginas = execucao::contar_paginas(&pdfium, &a.origem).unwrap_or(0);
                            (a.relativo.display().to_string(), paginas, a.destino)
                        })
                        .collect()
                })
                .map_err(|e| format!("{e:#}"));
            let _ = tx.send(Msg::Fila(r));
            ctx.request_repaint();
        });
    }

    /// Escolhe outra pasta de Entrada ou Saída, grava no config.ini e relê a fila.
    fn trocar_pasta(&mut self, chave: &str) {
        let atual = if chave == "Entrada" {
            &self.entrada
        } else {
            &self.saida
        };
        let titulo = format!(
            "Escolher a pasta de {}",
            if chave == "Entrada" {
                "Entrada"
            } else {
                "Saída"
            }
        );
        let Some(p) = configuracoes::escolher_pasta(&titulo, Path::new(atual)) else {
            return;
        };
        let valor = p.display().to_string();
        if let Err(e) = ocr_pdfa_core::config::atualizar_arquivo(
            &Config::arquivo(&self.base),
            &[("GERAL", chave, &valor)],
        ) {
            self.aviso = Some((
                "Erro".into(),
                format!("Não foi possível salvar no config.ini:\n{e:#}"),
            ));
            return;
        }
        self.escrever(&format!("\n{chave} = {valor} salvo no config.ini.\n"));
        self.ler_diretorios();
        self.rodar_diagnostico();
        self.carregar_fila();
    }

    fn escrever(&mut self, t: &str) {
        for (i, parte) in t.split('\n').enumerate() {
            if i == 0 {
                if let Some(ultima) = self.log.back_mut() {
                    ultima.push_str(parte);
                }
            } else {
                self.log.push_back(parte.to_owned());
            }
        }
        // log da tela limitado (o completo fica em Logs\processamento.log)
        const MAX_LINHAS: usize = 5_000;
        while self.log.len() > MAX_LINHAS {
            self.log.pop_front();
        }
    }

    /// Algo mudou na fila: a tela recalcula filtro, grupos e contagens.
    fn mudou(&mut self) {
        self.versao = self.versao.wrapping_add(1);
    }

    /// Linhas entraram ou saíram: refaz o índice por nome e a ordem.
    fn reindexar(&mut self) {
        self.indice = self
            .arquivos
            .iter()
            .enumerate()
            .map(|(i, l)| (l.nome.clone(), i))
            .collect();
        self.ordem_suja = true;
        self.ultimo_fim = None;
        self.recentes.clear();
        self.abertos.clear();
        self.aba = None;
        self.mudou();
    }

    fn acrescentar(&mut self, linha: LinhaArquivo) -> usize {
        let i = self.arquivos.len();
        self.indice.insert(linha.nome.clone(), i);
        self.arquivos.push(linha);
        self.ordem_suja = true;
        self.mudou();
        i
    }

    /// Recalcula o que a fila mostra, no máximo uma vez por quadro e só se mudou.
    /// Tudo O(n) (a ordem, O(n log n), só quando entra linha nova).
    fn atualizar_cache(&mut self) {
        if self.ordem_suja {
            let a = &self.arquivos;
            let mut ordem: Vec<usize> = (0..a.len()).collect();
            ordem.sort_unstable_by(|&x, &y| {
                (&a[x].pasta, &a[x].arquivo).cmp(&(&a[y].pasta, &a[y].arquivo))
            });
            self.ordem = ordem;
            self.com_subpastas = a.iter().any(|l| !l.pasta.is_empty());
            self.ordem_suja = false;
            self.mudou();
        }
        let busca = self.busca.trim().to_lowercase();
        let chave = (self.versao, self.filtro, busca);
        if self.cache.chave.as_ref() == Some(&chave) {
            return;
        }
        let a = &self.arquivos;
        let mut c = Contagem::default();
        let mut lendo = Vec::new();
        for (i, l) in a.iter().enumerate() {
            match l.status {
                Status::Ok => c.ok += 1,
                Status::Ressalva => c.ressalvas += 1,
                Status::Erro => c.erros += 1,
                Status::Ignorado => c.ignorados += 1,
                Status::NaFila => {
                    c.na_fila += 1;
                    c.paginas_na_fila += l.paginas;
                }
                Status::Processando => lendo.push(i),
            }
        }
        let busca = &chave.2;
        let mut visiveis = Vec::new();
        let mut membros: Vec<usize> = Vec::new();
        let mut k = 0;
        while k < self.ordem.len() {
            let pasta = &a[self.ordem[k]].pasta;
            membros.clear();
            while k < self.ordem.len() && a[self.ordem[k]].pasta == *pasta {
                let i = self.ordem[k];
                let l = &a[i];
                if fila::passa(self.filtro, l.status)
                    && (busca.is_empty() || l.minusculo.contains(busca.as_str()))
                {
                    membros.push(i);
                }
                k += 1;
            }
            let Some(&primeiro) = membros.first() else {
                continue;
            };
            if self.com_subpastas {
                visiveis.push(Item::Pasta {
                    primeiro,
                    arquivos: membros.len(),
                    paginas: membros.iter().map(|&i| a[i].paginas).sum(),
                });
                if self.recolhidas.contains(pasta) {
                    continue;
                }
            }
            visiveis.extend(membros.iter().map(|&i| Item::Arquivo(i)));
        }
        self.cache = CacheFila {
            chave: Some(chave),
            visiveis,
            contagem: c,
            lendo,
            grupos: recado::agrupar(a, &self.ordem),
        };
    }

    fn rodar_diagnostico(&mut self) {
        self.diagnostico = None;
        let (base, tx, ctx) = (self.base.clone(), self.tx.clone(), self.ctx.clone());
        let pdfium = self.pdfium.as_ref().map(|_| ()).map_err(Clone::clone);
        std::thread::spawn(move || {
            let (linhas, pronto) = diagnostico::diagnosticar(&base, pdfium);
            let mut texto = diagnostico::relatorio_texto(&linhas, pronto);
            texto.push_str(if pronto {
                "\nAmbiente pronto. Você já pode iniciar o processamento.\n"
            } else {
                "\nDiagnóstico encontrou problemas. Revise as configurações antes de iniciar.\n"
            });
            let _ = tx.send(Msg::Log(texto));
            let erros = linhas
                .iter()
                .filter(|l| l.nivel == diagnostico::Nivel::Erro)
                // só a primeira linha: o erro inteiro de uma DLL está no log
                .map(|l| {
                    let motivo = l.detalhe.lines().next().unwrap_or_default();
                    format!("{}: {}", l.nome, motivo.trim_end_matches([':', '(', ' ']))
                })
                .collect();
            let _ = tx.send(Msg::Diagnostico(pronto, erros));
            ctx.request_repaint();
        });
    }

    fn iniciar(&mut self) {
        let Ok(pdfium) = self.pdfium.clone() else {
            return;
        };
        let cancelar = Arc::new(AtomicBool::new(false));
        self.execucao = Some(Execucao {
            cancelar: cancelar.clone(),
            desde: Instant::now(),
        });
        self.progresso = Progresso::default();
        // a fila lida da Entrada fica; resultados de uma execução anterior saem
        self.arquivos.retain(|l| l.status == Status::NaFila);
        self.reindexar();
        self.resumo = None;
        self.selecionado = None;
        self.filtro = Filtro::Todos;
        self.mostrar_log = false;
        self.escrever("\nAnalisando carga de trabalho...\n");
        let (base, tx, ctx) = (self.base.clone(), self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            // cada página/arquivo gera eventos; a tela redesenha no máximo ~6x por
            // segundo por causa deles (antes era um redesenho por evento)
            let enviar = |m: Msg| {
                let _ = tx.send(m);
                ctx.request_repaint_after(Duration::from_millis(150));
            };
            let mut ao_iniciar = |i: &Inicio| {
                enviar(Msg::Log(texto_inicio(i)));
                enviar(Msg::Inicio {
                    paginas: i.paginas_a_processar,
                });
            };
            let mut eventos = |e: Evento| {
                if let Evento::Pagina {
                    feitas_lote,
                    total_lote,
                } = e
                {
                    enviar(Msg::Progresso {
                        feitas: feitas_lote,
                        total: total_lote,
                    });
                    return;
                }
                if let Some(m) = msg_do_evento(&e) {
                    enviar(m);
                }
                if let Some(t) = texto_evento(&e) {
                    enviar(Msg::Log(t));
                }
            };
            let r = execucao::rodar(
                &base,
                &pdfium,
                None,
                &cancelar,
                &mut ao_iniciar,
                &mut eventos,
            );
            let _ = tx.send(Msg::Fim(r.map_err(|e| format!("{e:#}"))));
            ctx.request_repaint();
        });
    }

    fn exportar_excel(&mut self) {
        let Ok(pdfium) = self.pdfium.clone() else {
            self.aviso = Some((
                "Erro".into(),
                "pdfium não carregou; veja o diagnóstico.".into(),
            ));
            return;
        };
        self.exportando = true;
        let (base, tx, ctx) = (self.base.clone(), self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let r = (|| -> anyhow::Result<PathBuf> {
                let cfg = Config::carregar(&base)?;
                let pastas = Pastas::new(&base, &cfg);
                let rel = Relatorio::new(&pastas.csv(), &pastas.xlsx())?;
                rel.exportar_excel(&|p| execucao::contar_paginas(&pdfium, p).unwrap_or(0))
            })();
            let _ = tx.send(Msg::Excel(r.map_err(|e| format!("{e:#}"))));
            ctx.request_repaint();
        });
    }

    /// Contagens da fila (do cache; `atualizar_cache` roda no começo do quadro).
    fn contagem(&mut self) -> Contagem {
        self.atualizar_cache();
        self.cache.contagem
    }

    fn receber(&mut self) {
        while let Ok(m) = self.rx.try_recv() {
            if let Some(md) = &mut self.medidor {
                md.msgs += 1;
            }
            match m {
                Msg::Log(t) => self.escrever(&t),
                Msg::Diagnostico(ok, erros) => {
                    self.diagnostico = Some(ok);
                    self.diag_erros = erros;
                }
                Msg::Inicio { paginas } => {
                    self.progresso.total = paginas;
                    self.progresso.inicio = Some(Instant::now());
                }
                Msg::Progresso { feitas, total } => {
                    self.progresso.feitas = feitas;
                    self.progresso.total = total;
                }
                Msg::ArquivoIniciado {
                    nome,
                    paginas,
                    destino,
                } => {
                    self.progresso.arquivo = nome.clone();
                    match self.indice.get(&nome).copied() {
                        Some(i) if self.arquivos[i].status == Status::NaFila => {
                            let l = &mut self.arquivos[i];
                            l.paginas = paginas;
                            l.feitas = 0;
                            l.status = Status::Processando;
                            l.detalhes.clear();
                            l.destino = destino;
                            self.mudou();
                        }
                        _ => {
                            self.acrescentar(LinhaArquivo::nova(
                                nome,
                                paginas,
                                Status::Processando,
                                destino,
                            ));
                        }
                    }
                }
                Msg::ProgressoArquivo { nome, feitas } => {
                    if let Some(&i) = self.indice.get(&nome)
                        && self.arquivos[i].status == Status::Processando
                    {
                        self.arquivos[i].feitas = feitas;
                    }
                }
                Msg::ArquivoFim {
                    nome,
                    status,
                    detalhes,
                    destino,
                } => {
                    let pos = self.indice.get(&nome).copied().filter(|&i| {
                        matches!(
                            self.arquivos[i].status,
                            Status::Processando | Status::NaFila
                        )
                    });
                    let i = match pos {
                        Some(i) => {
                            let l = &mut self.arquivos[i];
                            l.destino = destino;
                            l.status = status;
                            l.detalhes = detalhes;
                            if status != Status::Erro {
                                l.feitas = l.paginas;
                            }
                            self.mudou();
                            i
                        }
                        None => {
                            let mut l = LinhaArquivo::nova(nome, 0, status, destino);
                            l.detalhes = detalhes;
                            self.acrescentar(l)
                        }
                    };
                    self.ultimo_fim = Some(i);
                    if status != Status::Ignorado {
                        self.recentes.push_front(i);
                        self.recentes.truncate(8);
                    }
                }
                Msg::AvisoArquivo { nome, texto } => {
                    let pos = match &nome {
                        Some(n) => self.indice.get(n).copied(),
                        None => self.ultimo_fim,
                    };
                    if let Some(i) = pos {
                        let l = &mut self.arquivos[i];
                        l.detalhes.push(texto);
                        if l.status == Status::Ok {
                            l.status = Status::Ressalva;
                        }
                        self.mudou();
                    }
                }
                Msg::Fim(r) => {
                    self.execucao = None;
                    self.progresso.fim = Some(Instant::now());
                    self.progresso.arquivo.clear();
                    let tempo = self
                        .progresso
                        .inicio
                        .map(|i| lote::formatar_tempo(i.elapsed().as_secs_f64()))
                        .unwrap_or_default();
                    self.aba = None;
                    // quem ficou no meio (cancelado ou parado por erro) volta a esperar
                    for l in &mut self.arquivos {
                        if l.status == Status::Processando {
                            l.status = Status::NaFila;
                        }
                    }
                    self.mudou();
                    match r {
                        Ok((t, cancelado)) => {
                            self.resumo = Some(ResumoFinal {
                                cancelado,
                                tempo: tempo.clone(),
                                erro_fatal: None,
                            });
                            let igual = "=".repeat(60);
                            self.escrever(&format!(
                                "\n{igual}\n{}\n{igual}\nArquivos OK     : {}\n  (refeitos)    : {}\nIgnorados       : {}\nErros           : {}\nTempo total     : {tempo}\n{igual}\n",
                                if cancelado { "CANCELADO" } else { "FINALIZADO" },
                                t.processados,
                                t.reprocessados,
                                t.ignorados,
                                t.erros
                            ));
                            if cancelado {
                                self.escrever("Os arquivos interrompidos ficaram na Entrada e vão continuar da página onde pararam.\n");
                            }
                        }
                        Err(e) => {
                            self.resumo = Some(ResumoFinal {
                                cancelado: false,
                                tempo,
                                erro_fatal: Some(e.clone()),
                            });
                            self.escrever(&format!(
                                "\nERRO FATAL: {e}\nDetalhes em Logs\\erro_execucao.log\n"
                            ));
                        }
                    }
                    if self.fechar_ao_terminar {
                        self.ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                }
                Msg::Fila(r) => {
                    self.lendo_fila = false;
                    if self.execucao.is_some() {
                        continue;
                    }
                    match r {
                        Ok(lista) => {
                            self.arquivos = lista
                                .into_iter()
                                .map(|(nome, paginas, destino)| {
                                    LinhaArquivo::nova(nome, paginas, Status::NaFila, destino)
                                })
                                .collect();
                            self.reindexar();
                            self.resumo = None;
                            self.selecionado = None;
                            self.filtro = Filtro::Todos;
                        }
                        Err(e) => {
                            self.escrever(&format!("\nNão foi possível ler a Entrada: {e}\n"))
                        }
                    }
                }
                Msg::Excel(r) => {
                    self.exportando = false;
                    self.aviso = Some(match r {
                        Ok(p) => (
                            "Exportação Excel".into(),
                            format!("Planilha gerada com sucesso:\n{}", p.display()),
                        ),
                        Err(e) => (
                            "Erro".into(),
                            format!("Não foi possível exportar o Excel:\n{e}"),
                        ),
                    });
                }
            }
        }
    }
}

fn texto_inicio(i: &Inicio) -> String {
    let igual = "=".repeat(60);
    let sim_nao = |b: bool| if b { "SIM" } else { "não" };
    let mut t = format!(
        "\n{igual}\nOCR PDFA v2\n{igual}\n\
         Total de arquivos encontrados : {} ({} páginas)\n\
         Arquivos a processar          : {}\n\
         Somente PDF/A (sem OCR)       : {}\n\
         Remover PDF/A                 : {}\n\
         Páginas a processar           : {}\n\
         Modo de qualidade             : {} (modelo {} @ {} dpi)\n\
         Saída                         : {}\n",
        i.arquivos,
        i.paginas_encontradas,
        i.arquivos_a_processar,
        sim_nao(i.acao == lote::Acao::SomentePdfa),
        sim_nao(i.acao == lote::Acao::RemoverPdfa),
        i.paginas_a_processar,
        execucao::nome_modo(i.modo),
        i.perfil.nome_modelo,
        i.perfil.dpi,
        if i.pdfa { "PDF/A-2b" } else { "PDF" },
    );
    if let Some(d) = &i.workers {
        t.push_str(&format!(
            "Workers de OCR                : {} (núcleos físicos={}, RAM livre={})\n",
            d.workers,
            d.nucleos,
            d.ram_livre_mb
                .map(|r| format!("{r} MB"))
                .unwrap_or_else(|| "?".into())
        ));
    }
    for a in &i.avisos {
        t.push_str(&format!("AVISO: {a}\n"));
    }
    t.push('\n');
    t
}

/// O mesmo texto que o CLI imprime para cada evento.
fn texto_evento(e: &Evento) -> Option<String> {
    Some(match e {
        Evento::Ignorado { i, n, item, .. } => {
            format!(
                "[{i}/{n}] {} -> [IGNORADO]\n",
                item.arquivo.relativo.display()
            )
        }
        Evento::ReprocessarSemSaida { i, n, item } => format!(
            "[{i}/{n}] {} -> [REPROCESSAR: saída ausente]\n",
            item.arquivo.relativo.display()
        ),
        Evento::Iniciando { i, n, item } => {
            format!(
                "[{i}/{n}] {} ({} pág.)\n",
                item.arquivo.relativo.display(),
                item.paginas
            )
        }
        Evento::Concluido {
            item,
            saida,
            marca,
            resultado,
        } => {
            let mut t = format!("   [{marca}] {}\n", item.arquivo.relativo.display());
            if *saida != item.arquivo.destino {
                t.push_str(&format!("   gravado como {}\n", saida.display()));
            }
            for (p, erro) in &resultado.erros_pagina {
                t.push_str(&format!("   [AVISO] página {p} ficou sem texto: {erro}\n"));
            }
            for a in &resultado.avisos {
                t.push_str(&format!("   AVISO: {a}\n"));
            }
            for n in &resultado.notas {
                t.push_str(&format!("   nota: {n}\n"));
            }
            t
        }
        Evento::Falhou { item, marca, erro } => {
            format!("   [{marca}] {}: {erro}\n", item.arquivo.relativo.display())
        }
        Evento::Backup {
            destino: None,
            item,
        } => format!(
            "   [AVISO] não foi possível mover para backup: {}\n",
            item.arquivo.relativo.display()
        ),
        Evento::Backup { .. } | Evento::Pagina { .. } | Evento::ProgressoArquivo { .. } => {
            return None;
        }
        Evento::Aviso(a) => format!("   AVISO: {a}\n"),
    })
}

/// O que a lista de arquivos precisa saber de cada evento do lote.
fn msg_do_evento(e: &Evento) -> Option<Msg> {
    let nome = |item: &lote::Item| item.arquivo.relativo.display().to_string();
    Some(match e {
        Evento::Iniciando { item, .. } => Msg::ArquivoIniciado {
            nome: nome(item),
            paginas: item.paginas,
            destino: item.arquivo.destino.clone(),
        },
        Evento::ProgressoArquivo { item, feitas, .. } => Msg::ProgressoArquivo {
            nome: nome(item),
            feitas: *feitas,
        },
        Evento::Ignorado { item, motivo, .. } => Msg::ArquivoFim {
            nome: nome(item),
            status: Status::Ignorado,
            detalhes: vec![motivo.rotulo().to_owned()],
            destino: fileops::saida_existente(&item.arquivo.destino),
        },
        Evento::Concluido {
            item,
            saida,
            resultado,
            ..
        } => {
            let mut detalhes: Vec<String> = resultado
                .erros_pagina
                .iter()
                .map(|(p, erro)| format!("página {p} ficou sem texto: {erro}"))
                .chain(resultado.avisos.iter().cloned())
                .collect();
            let status = if detalhes.is_empty() {
                Status::Ok
            } else {
                Status::Ressalva
            };
            detalhes.extend(resultado.notas.iter().map(|n| format!("nota: {n}")));
            Msg::ArquivoFim {
                nome: nome(item),
                status,
                detalhes,
                destino: saida.to_path_buf(),
            }
        }
        Evento::Falhou { item, erro, .. } => Msg::ArquivoFim {
            nome: nome(item),
            status: Status::Erro,
            detalhes: vec![erro.to_string()],
            destino: item.arquivo.destino.clone(),
        },
        Evento::Backup {
            item,
            destino: None,
        } => Msg::AvisoArquivo {
            nome: Some(nome(item)),
            texto: "não foi possível mover o original para o Backup".into(),
        },
        Evento::Aviso(a) => Msg::AvisoArquivo {
            nome: None,
            texto: a.clone(),
        },
        _ => return None,
    })
}

/// Abre uma pasta no Explorer (cria se não existir).
fn abrir_pasta(p: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(p)?;
    let programa = if cfg!(windows) {
        "explorer"
    } else {
        "xdg-open"
    };
    std::process::Command::new(programa)
        .arg(p)
        .spawn()
        .map(|_| ())
}

impl eframe::App for Painel {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let t0 = Instant::now();
        self.ui_interna(ui);
        if let Some(md) = &mut self.medidor {
            let ms = t0.elapsed().as_secs_f64() * 1000.0;
            md.quadros += 1;
            md.soma_ms += ms;
            md.max_ms = md.max_ms.max(ms);
            if md.janela.elapsed().as_secs_f64() >= 2.0 {
                let rss = std::fs::read_to_string("/proc/self/statm")
                    .ok()
                    .and_then(|s| s.split_whitespace().nth(1)?.parse::<u64>().ok())
                    .map(|p| p * 4 / 1024)
                    .unwrap_or(0);
                eprintln!(
                    "MEDIR quadros={} media_ms={:.1} max_ms={:.1} msgs={} arquivos={} log_linhas={} rss_mb={} feitas={}/{}",
                    md.quadros,
                    md.soma_ms / md.quadros as f64,
                    md.max_ms,
                    md.msgs,
                    self.arquivos.len(),
                    self.log.len(),
                    rss,
                    self.progresso.feitas,
                    self.progresso.total
                );
                *md = Medidor {
                    janela: Instant::now(),
                    quadros: 0,
                    soma_ms: 0.0,
                    max_ms: 0.0,
                    msgs: 0,
                };
            }
        }
    }
}

impl Painel {
    fn ui_interna(&mut self, ui: &mut egui::Ui) {
        self.receber();
        self.atualizar_cache();
        let ctx = ui.ctx().clone();
        let rodando = self.execucao.is_some();

        // fechar no meio do processamento: cancela e espera as páginas em andamento
        if ctx.input(|i| i.viewport().close_requested()) && rodando {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            if let Some(e) = &self.execucao {
                e.cancelar.store(true, Ordering::Relaxed);
            }
            if !self.fechar_ao_terminar {
                self.escrever("\nFechando: aguardando as páginas em andamento terminarem...\n");
            }
            self.fechar_ao_terminar = true;
        }
        if rodando {
            // atualiza velocidade/ETA mesmo sem eventos novos
            ctx.request_repaint_after(std::time::Duration::from_millis(500));
        }

        self.tela(ui, rodando);

        if let Some(cfg) = &mut self.config {
            match cfg.mostrar(&ctx) {
                configuracoes::Resultado::Aberta => {}
                configuracoes::Resultado::Cancelada => self.config = None,
                configuracoes::Resultado::Salva => {
                    self.config = None;
                    self.ler_diretorios();
                    self.escrever("\nConfigurações salvas.\n");
                    self.rodar_diagnostico();
                    self.carregar_fila();
                }
            }
        }

        if let Some((titulo, texto)) = &self.aviso {
            let mut fechar = false;
            let r = egui::Modal::new(egui::Id::unique("aviso")).show(&ctx, |ui| {
                ui.set_max_width(460.0);
                ui.label(rotulo(titulo).size(16.0));
                ui.add_space(8.0);
                ui.label(texto.as_str());
                ui.add_space(12.0);
                if ui
                    .add(visual::botao_cheio("OK").min_size(egui::vec2(100.0, 28.0)))
                    .clicked()
                {
                    fechar = true;
                }
            });
            if fechar || r.should_close() {
                self.aviso = None;
            }
        }
    }
}
