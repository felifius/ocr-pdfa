//! O lote completo a partir da pasta do programa (o que o `processar.py` fazia),
//! usado pela tela e pelo CLI: lê o config, abre estado/log/relatório, planeja e
//! executa (OCR em paralelo; Somente/Remover PDF/A um arquivo por vez).

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use anyhow::{Result, bail};
use pdfium_render::prelude::Pdfium;

use crate::config::{Config, Modo};
use crate::estado::Estado;
use crate::log::{Logger, gravar_erro_execucao};
use crate::lote::{self, Acao, Contexto, Evento, Pastas, ResultadoArquivo, Totais};
use crate::ocr::OcrEngine;
use crate::ocr::paddle::{self, Maximo};
use crate::ocr::tesseract::Tesseract;
use crate::pipeline::{self, Opcoes};
use crate::relatorio::Relatorio;
use crate::sistema::{self, Dimensionamento};
use crate::{Motor, Perfil, paralelo, perfil};

/// Único idioma embutido; outro valor no config.ini usa este, com aviso.
pub const IDIOMA: &str = "por";

/// O que vai ser feito, para mostrar antes de começar.
#[derive(Debug, Clone)]
pub struct Inicio {
    pub arquivos: usize,
    pub paginas_encontradas: usize,
    pub arquivos_a_processar: usize,
    pub paginas_a_processar: usize,
    pub acao: Acao,
    pub modo: Modo,
    pub perfil: Perfil,
    pub pdfa: bool,
    pub backup: PathBuf,
    /// Só quando há OCR a fazer.
    pub workers: Option<Dimensionamento>,
    pub avisos: Vec<String>,
}

pub fn nome_modo(m: Modo) -> &'static str {
    match m {
        Modo::Leve => "Leve",
        Modo::Normal => "Normal",
        Modo::Maximo => "Máximo",
    }
}

/// Contagem de páginas pelo pdfium (`None` se não abrir).
pub fn contar_paginas(pdfium: &Pdfium, p: &Path) -> Option<usize> {
    pdfium
        .load_pdf_from_file(p, None)
        .ok()
        .map(|d| d.pages().len() as usize)
}

/// Motores do OCR, um por worker. No Máximo, se o PaddleOCR não carregar (ex.: sem
/// o `onnxruntime.dll` em `pasta_ort`), usa o Tesseract best e devolve o aviso.
#[allow(clippy::type_complexity)]
pub fn criar_motores(
    perfil: &Perfil,
    n: usize,
    pasta_ort: &Path,
) -> Result<(Vec<Box<dyn OcrEngine>>, Option<String>)> {
    let n = n.max(1);
    let mut aviso = None;
    if perfil.motor == Motor::Paddle {
        let paddle: Result<Vec<Box<dyn OcrEngine>>> = (0..n)
            .map(|_| Ok(Box::new(Maximo::new(pasta_ort, perfil.modelo)?) as Box<dyn OcrEngine>))
            .collect();
        match paddle {
            Ok(m) => return Ok((m, None)),
            Err(e) => {
                aviso = Some(format!(
                    "PaddleOCR indisponível ({e:#}); o modo Máximo vai usar o Tesseract best."
                ))
            }
        }
    }
    let mut v: Vec<Box<dyn OcrEngine>> = Vec::with_capacity(n);
    for _ in 0..n {
        v.push(Box::new(Tesseract::new(perfil.modelo, IDIOMA)?));
    }
    Ok((v, aviso))
}

/// Roda o lote. `jobs` troca o `Jobs` do config só nesta execução. Erro fatal
/// (config, pastas) vai para `Logs/erro_execucao.log` e volta como `Err`.
/// Devolve os totais e se foi cancelado.
pub fn rodar(
    base: &Path,
    pdfium: &Pdfium,
    jobs: Option<u32>,
    cancelar: &AtomicBool,
    ao_iniciar: &mut dyn FnMut(&Inicio),
    eventos: &mut dyn FnMut(Evento),
) -> Result<(Totais, bool)> {
    let r = rodar_interno(base, pdfium, jobs, cancelar, ao_iniciar, eventos);
    if let Err(e) = &r {
        gravar_erro_execucao(
            &base.join("Logs").join("erro_execucao.log"),
            "Erro fatal no processamento do OCR.",
            Some(&format!("{e:?}")),
        );
    }
    r
}

fn rodar_interno(
    base: &Path,
    pdfium: &Pdfium,
    jobs: Option<u32>,
    cancelar: &AtomicBool,
    ao_iniciar: &mut dyn FnMut(&Inicio),
    eventos: &mut dyn FnMut(Evento),
) -> Result<(Totais, bool)> {
    let cfg = Config::carregar(base)?;
    let pastas = Pastas::new(base, &cfg);
    pastas.criar()?;
    let (mut estado, aviso_estado) = Estado::abrir(&pastas.estado())?;
    let logger = Logger::new(&pastas.log());
    let relatorio = Relatorio::new(&pastas.csv(), &pastas.xlsx())?;
    let mut perfil = perfil(cfg.modo, cfg.modelo);
    let acao = Acao::do_config(&cfg);
    let plano = lote::planejar(&cfg, &pastas, &estado, &|p| contar_paginas(pdfium, p));

    let mut avisos: Vec<String> = aviso_estado.into_iter().collect();
    if acao == Acao::Ocr && !cfg.idioma.trim().eq_ignore_ascii_case(IDIOMA) {
        avisos.push(format!(
            "Idioma={} não está embutido; usando por (português).",
            cfg.idioma.trim()
        ));
    }
    let ocr = acao == Acao::Ocr && plano.arquivos_a_processar > 0;
    let workers = ocr.then(|| {
        sistema::dimensionar(
            jobs.unwrap_or(cfg.jobs),
            sistema::nucleos_fisicos(),
            sistema::ram_livre_mb(),
            sistema::ram_por_worker_mb(&perfil),
        )
    });
    let motores = match &workers {
        Some(d) => {
            let (m, aviso) = criar_motores(&perfil, d.workers, &paddle::pasta_padrao())?;
            if let Some(a) = aviso {
                avisos.push(a);
                perfil.motor = Motor::Tesseract;
                perfil.nome_modelo = "best";
            }
            m
        }
        None => Vec::new(),
    };
    ao_iniciar(&Inicio {
        arquivos: plano.itens.len(),
        paginas_encontradas: plano.paginas_encontradas,
        arquivos_a_processar: plano.arquivos_a_processar,
        paginas_a_processar: plano.paginas_a_processar,
        acao,
        modo: cfg.modo,
        perfil,
        pdfa: cfg.pdfa,
        backup: pastas.backup.clone(),
        workers: workers.clone(),
        avisos,
    });

    let opcoes = Opcoes {
        dpi: perfil.dpi,
        idioma: IDIOMA.into(),
        forcar_ocr: false,
        pdfa: cfg.pdfa,
    };
    let ctx = Contexto {
        cfg: &cfg,
        pastas: &pastas,
        estado: &mut estado,
        logger: &logger,
        relatorio: &relatorio,
    };
    if workers.is_some() {
        // motor, modelo e dpi entram na chave: trocar de modo refaz o arquivo do zero
        let assinatura = format!("{:?}-{}-{}", perfil.motor, perfil.nome_modelo, perfil.dpi);
        let etapas = paralelo::etapas(pdfium, motores, opcoes, Some(assinatura));
        return Ok(paralelo::executar(ctx, &plano, etapas, cancelar, eventos));
    }
    let mut processar = |item: &lote::Item,
                         acao: Acao,
                         _prog: &mut dyn FnMut(usize, usize)|
     -> Result<ResultadoArquivo> {
        let (origem, destino) = (&item.arquivo.origem, &item.arquivo.destino);
        match acao {
            Acao::RemoverPdfa => {
                pipeline::remover_pdfa(origem, destino)?;
                Ok(ResultadoArquivo::default())
            }
            Acao::SomentePdfa => {
                let m = pipeline::converter_para_pdfa(origem, destino)?;
                Ok(ResultadoArquivo {
                    avisos: m.avisos,
                    notas: m.correcoes,
                    ..Default::default()
                })
            }
            // sem arquivos a processar o OCR não chega aqui
            Acao::Ocr => bail!("OCR não passa pelo executor sequencial"),
        }
    };
    Ok(lote::executar(
        ctx,
        &plano,
        &mut processar,
        cancelar,
        eventos,
    ))
}
