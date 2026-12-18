//! CLI headless (automação e testes).
//!
//! Sem argumentos, processa a pasta Entrada inteira usando o `Config/config.ini`
//! que fica ao lado do exe (o que o `processar.py` fazia). Também processa um
//! arquivo avulso e exporta o Excel de páginas.

use std::cell::Cell;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use anyhow::{Context, Result, bail};
use ocr_pdfa_core::config::{Config, Modelo, Modo, ler_modo};
use ocr_pdfa_core::execucao::{self, IDIOMA, Inicio};
use ocr_pdfa_core::lote::{self, Acao, Evento, Pastas};
use ocr_pdfa_core::pipeline::{self, Opcoes};
use ocr_pdfa_core::relatorio::Relatorio;
use ocr_pdfa_core::sistema::Dimensionamento;
use ocr_pdfa_core::{fileops, perfil, render};

const USO: &str = "uso:
  ocr-pdfa-cli                                processa a pasta Entrada (Config\\config.ini ao lado do exe)
  ocr-pdfa-cli --pasta <dir>                  idem, usando <dir> como pasta do programa
  ocr-pdfa-cli --jobs <n>                     idem, trocando o Jobs do config (0 = automático)
  ocr-pdfa-cli --exportar-excel [--pasta <dir>]   gera Relatorios\\relatorio_paginas.xlsx
  ocr-pdfa-cli <entrada.pdf> <saida.pdf> [opções]   um arquivo só
      --pdf              saída PDF comum (padrão: PDF/A-2b)
      --modo <m>         leve | normal | maximo (padrão: normal)
      --modelo <m>       best | fast (padrão: o do modo; no maximo, troca o PaddleOCR pelo Tesseract)
      --dpi <n>          troca o dpi do modo
  ocr-pdfa-cli --somente-pdfa <entrada.pdf> <saida.pdf>   só converte para PDF/A, sem OCR
  ocr-pdfa-cli --remover-pdfa <entrada.pdf> <saida.pdf>   remove a marcação PDF/A";

fn main() -> ExitCode {
    // O paralelismo é nosso (entre páginas); o Tesseract não deve abrir threads
    // próprias. O do vcpkg (Windows) é compilado sem OpenMP; a libtesseract do Linux
    // (só desenvolvimento) tem OpenMP, que lê OMP_THREAD_LIMIT ao carregar, antes do
    // main: lá o programa se reinicia uma vez com a variável definida.
    ocr_pdfa_core::sistema::reiniciar_sem_openmp();
    match executar() {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(2), // terminou, mas algum arquivo deu erro
        Err(e) => {
            limpar_linha();
            eprintln!("ERRO: {e:#}");
            ExitCode::FAILURE
        }
    }
}

enum Comando {
    Lote,
    ExportarExcel,
    Arquivo,
    SomentePdfa,
    RemoverPdfa,
}

fn executar() -> Result<bool> {
    let mut comando = None;
    let mut pasta = None;
    let mut jobs = None;
    let mut pdfa = true;
    let mut modo = Modo::Normal;
    let mut modelo = Modelo::Auto;
    let mut dpi = None;
    let mut arquivos = Vec::new();
    let mut args = std::env::args_os().skip(1);
    while let Some(a) = args.next() {
        match a.to_string_lossy().as_ref() {
            "--somente-pdfa" => comando = Some(Comando::SomentePdfa),
            "--remover-pdfa" => comando = Some(Comando::RemoverPdfa),
            "--exportar-excel" => comando = Some(Comando::ExportarExcel),
            "--pasta" => pasta = Some(PathBuf::from(valor(&mut args, "--pasta")?)),
            "--jobs" => {
                let v = valor(&mut args, "--jobs")?.to_string_lossy().into_owned();
                jobs = Some(
                    v.parse()
                        .with_context(|| format!("--jobs inválido: '{v}'"))?,
                );
            }
            "--pdf" => pdfa = false,
            "--modo" => modo = ler_modo(&valor(&mut args, "--modo")?.to_string_lossy()),
            "--modelo" => {
                let v = valor(&mut args, "--modelo")?
                    .to_string_lossy()
                    .to_lowercase();
                modelo = match v.as_str() {
                    "best" => Modelo::Best,
                    "fast" => Modelo::Fast,
                    _ => bail!("modelo inválido: '{v}' (use best ou fast)"),
                };
            }
            "--dpi" => {
                let v = valor(&mut args, "--dpi")?.to_string_lossy().into_owned();
                dpi = Some(
                    v.parse()
                        .ok()
                        .filter(|d| (72..=1200).contains(d))
                        .with_context(|| {
                            format!("dpi inválido: '{v}' (use um número entre 72 e 1200)")
                        })?,
                );
            }
            "-h" | "--help" => {
                println!("{USO}");
                return Ok(true);
            }
            outro if outro.starts_with("--") => bail!("opção desconhecida: {outro}\n{USO}"),
            _ => arquivos.push(PathBuf::from(a)),
        }
    }
    let comando = comando.unwrap_or(if arquivos.is_empty() {
        Comando::Lote
    } else {
        Comando::Arquivo
    });
    let pasta_exe = std::env::current_exe()?
        .parent()
        .context("pasta do executável")?
        .to_path_buf();
    let base = pasta.unwrap_or_else(|| pasta_exe.clone());
    // DLLs em <exe>\bibliotecas (ou ao lado do exe); daqui em diante "pasta_exe"
    // é onde estão as DLLs
    let pasta_exe = ocr_pdfa_core::bibliotecas::preparar(&pasta_exe);

    match comando {
        Comando::Lote => processar_lote(&base, &pasta_exe, jobs).map_err(|e| {
            let erro_log = base.join("Logs").join("erro_execucao.log");
            e.context(format!(
                "ERRO FATAL. Detalhes gravados em: {}",
                erro_log.display()
            ))
        }),
        Comando::ExportarExcel => {
            let cfg = Config::carregar(&base)?;
            let pastas = Pastas::new(&base, &cfg);
            let rel = Relatorio::new(&pastas.csv(), &pastas.xlsx())?;
            let pdfium = render::carregar_pdfium(&pasta_exe)?;
            let salvo =
                rel.exportar_excel(&|p| execucao::contar_paginas(&pdfium, p).unwrap_or(0))?;
            println!("Excel salvo em {}", salvo.display());
            Ok(true)
        }
        Comando::Arquivo | Comando::SomentePdfa | Comando::RemoverPdfa => {
            let [entrada, saida] = <[PathBuf; 2]>::try_from(arquivos)
                .map_err(|v| anyhow::anyhow!("esperava 2 arquivos, recebi {}\n{USO}", v.len()))?;
            let inicio = Instant::now();
            match comando {
                Comando::SomentePdfa => {
                    let m = pipeline::converter_para_pdfa(&entrada, &saida)?;
                    println!(
                        "PDF/A salvo em {} | {:.1} s",
                        saida.display(),
                        inicio.elapsed().as_secs_f64()
                    );
                    imprimir_avisos(&m.avisos);
                    imprimir_notas(&m.correcoes);
                }
                Comando::RemoverPdfa => {
                    pipeline::remover_pdfa(&entrada, &saida)?;
                    println!("marcação PDF/A removida, salvo em {}", saida.display());
                }
                _ => {
                    let mut p = perfil(modo, modelo);
                    if let Some(d) = dpi {
                        p.dpi = d;
                    }
                    let pdfium = render::carregar_pdfium(&pasta_exe)?;
                    let (mut motores, aviso) = execucao::criar_motores(&p, 1, &pasta_exe)?;
                    if let Some(a) = aviso {
                        println!("AVISO: {a}");
                        p.nome_modelo = "best";
                    }
                    let opcoes = Opcoes {
                        dpi: p.dpi,
                        idioma: IDIOMA.into(),
                        forcar_ocr: false,
                        pdfa,
                    };
                    let resumo = pipeline::processar_arquivo(
                        &pdfium,
                        motores[0].as_mut(),
                        &entrada,
                        &saida,
                        &opcoes,
                        |f, t| {
                            eprint!("\rpágina {f}/{t}");
                        },
                    )?;
                    limpar_linha();
                    println!(
                        "{} páginas: {} com OCR, {} já tinham texto, {} com erro | {} | modelo {} @ {} dpi | {:.1} s | salvo em {}",
                        resumo.paginas,
                        resumo.com_ocr,
                        resumo.com_texto,
                        resumo.erros.len(),
                        if pdfa { "PDF/A-2b" } else { "PDF" },
                        p.nome_modelo,
                        p.dpi,
                        inicio.elapsed().as_secs_f64(),
                        saida.display()
                    );
                    for (pagina, erro) in &resumo.erros {
                        println!("  ERRO página {pagina}: {erro}");
                    }
                    imprimir_avisos(&resumo.avisos);
                    imprimir_notas(&resumo.notas);
                }
            }
            if let Err(e) = fileops::copiar_data(&entrada, &saida) {
                println!("AVISO: {e:#}");
            }
            Ok(true)
        }
    }
}

fn valor(
    args: &mut impl Iterator<Item = std::ffi::OsString>,
    op: &str,
) -> Result<std::ffi::OsString> {
    args.next().with_context(|| format!("{op} sem valor"))
}

/// O fluxo do `processar.py`. Devolve `false` se algum arquivo deu erro.
fn processar_lote(base: &Path, pasta_exe: &Path, jobs: Option<u32>) -> Result<bool> {
    let pdfium = render::carregar_pdfium(pasta_exe)?;
    let inicio = Cell::new(Instant::now());
    let linha = "=".repeat(60);
    println!("\nAnalisando carga de trabalho...");
    let mut ao_iniciar = |i: &Inicio| {
        let sim_nao = |b: bool| if b { "SIM" } else { "não" };
        println!("\n{linha}\nOCR PDFA v2\n{linha}");
        println!(
            "Total de arquivos encontrados : {} ({} páginas)",
            i.arquivos, i.paginas_encontradas
        );
        println!("Arquivos a processar          : {}", i.arquivos_a_processar);
        println!(
            "Somente PDF/A (sem OCR)       : {}",
            sim_nao(i.acao == Acao::SomentePdfa)
        );
        println!(
            "Remover PDF/A                 : {}",
            sim_nao(i.acao == Acao::RemoverPdfa)
        );
        println!("Páginas a processar           : {}", i.paginas_a_processar);
        println!(
            "Modo de qualidade             : {} (modelo {} @ {} dpi)",
            execucao::nome_modo(i.modo),
            i.perfil.nome_modelo,
            i.perfil.dpi
        );
        println!(
            "Saída                         : {}",
            if i.pdfa { "PDF/A-2b" } else { "PDF" }
        );
        if let Some(d) = &i.workers {
            println!("Workers de OCR                : {}", descrever_workers(d));
        }
        for a in &i.avisos {
            println!("AVISO: {a}");
        }
        println!();
        inicio.set(Instant::now());
    };
    let mut eventos = |e: Evento| match e {
        Evento::Ignorado { i, n, item, .. } => {
            limpar_linha();
            println!(
                "[{i}/{n}] {} -> [IGNORADO]",
                item.arquivo.relativo.display()
            );
        }
        Evento::ReprocessarSemSaida { i, n, item } => {
            limpar_linha();
            println!(
                "[{i}/{n}] {} -> [REPROCESSAR: saída ausente]",
                item.arquivo.relativo.display()
            );
        }
        Evento::Iniciando { i, n, item } => {
            limpar_linha();
            println!(
                "[{i}/{n}] {} ({} pág.)",
                item.arquivo.relativo.display(),
                item.paginas
            );
        }
        Evento::Pagina {
            feitas_lote,
            total_lote,
        } => {
            let (vel, resto) = lote::ritmo(
                inicio.get().elapsed().as_secs_f64(),
                feitas_lote,
                total_lote,
            );
            let eta = resto
                .map(|r| format!(" | faltam ~{}", lote::formatar_tempo(r)))
                .unwrap_or_default();
            eprint!("\r  OCR {feitas_lote}/{total_lote} pág. | {vel:.1} pág./min{eta}    ");
            let _ = std::io::stderr().flush();
        }
        Evento::Concluido {
            item,
            saida,
            marca,
            resultado,
        } => {
            limpar_linha();
            println!("   [{marca}] {}", item.arquivo.relativo.display());
            if *saida != item.arquivo.destino {
                println!("   gravado como {}", saida.display());
            }
            for (p, erro) in &resultado.erros_pagina {
                println!("   [AVISO] página {p} ficou sem texto: {erro}");
            }
            imprimir_avisos(&resultado.avisos);
            imprimir_notas(&resultado.notas);
        }
        Evento::Falhou { item, marca, erro } => {
            limpar_linha();
            println!("   [{marca}] {}: {erro}", item.arquivo.relativo.display());
        }
        Evento::Backup { destino, .. } => {
            limpar_linha();
            match destino {
                Some(_) => println!("   [BACKUP] arquivo movido"),
                None => println!("   [AVISO] não foi possível mover para backup"),
            }
        }
        Evento::ProgressoArquivo { .. } => {}
        Evento::Aviso(a) => {
            limpar_linha();
            println!("   AVISO: {a}");
        }
    };

    let r = execucao::rodar(
        base,
        &pdfium,
        jobs,
        &AtomicBool::new(false),
        &mut ao_iniciar,
        &mut eventos,
    );
    limpar_linha();
    let (t, cancelado) = r?;
    if cancelado {
        println!(
            "\nCANCELADO: os arquivos interrompidos ficaram na Entrada e vão continuar da página onde pararam."
        );
    }
    println!("\n{linha}\nFINALIZADO\n{linha}");
    println!("Arquivos OK     : {}", t.processados);
    println!("  (refeitos)    : {}", t.reprocessados);
    println!("Ignorados       : {}", t.ignorados);
    println!("Erros           : {}", t.erros);
    println!("Backup          : {}", base.join("Backup").display());
    println!(
        "Tempo total     : {}",
        lote::formatar_tempo(inicio.get().elapsed().as_secs_f64())
    );
    println!("{linha}");
    println!(
        "\nDica: ocr-pdfa-cli --exportar-excel gera a planilha com nome e páginas dos arquivos."
    );
    Ok(t.erros == 0)
}

fn descrever_workers(d: &Dimensionamento) -> String {
    let limitado = d.workers
        < d.nucleos.min(if d.jobs == 0 {
            usize::MAX
        } else {
            d.jobs as usize
        });
    format!(
        "{} (Jobs={}, núcleos físicos={}, RAM livre={}){}",
        d.workers,
        if d.jobs == 0 {
            "auto".to_owned()
        } else {
            d.jobs.to_string()
        },
        d.nucleos,
        d.ram_livre_mb
            .map(|r| format!("{r} MB"))
            .unwrap_or_else(|| "?".into()),
        if limitado { " limitado pela RAM" } else { "" }
    )
}

/// Apaga a linha de progresso (escrita com \r no stderr) antes de imprimir outra coisa.
fn limpar_linha() {
    eprint!("\r{:79}\r", "");
}

fn imprimir_notas(notas: &[String]) {
    for n in notas {
        println!("  nota: {n}");
    }
}

fn imprimir_avisos(avisos: &[String]) {
    for a in avisos {
        println!("  AVISO: {a}");
    }
}
