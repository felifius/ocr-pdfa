//! Lote em paralelo (especificação, seção 7). A unidade de trabalho é a página:
//!
//! ```text
//!  leitor (1 thread, pdfium) ──fila limitada de imagens──► N workers (1 Tesseract cada)
//!        │ páginas com texto / erros de renderização               │ palavras
//!        └──────────────────────────► coordenador ◄────────────────┘
//!                       (esta thread: montador por arquivo + escritor único
//!                        de estado, relatório e log)
//! ```
//!
//! - O pdfium não é thread-safe; por isso uma thread só lê e renderiza. Renderizar
//!   é rápido perto do OCR, então os workers não ficam esperando.
//! - A fila tem capacidade = nº de workers: no máximo `2 × workers + 1` imagens
//!   vivas (fila + uma em cada worker + a que o leitor está entregando).
//! - O leitor já abre o próximo arquivo enquanto os workers terminam o anterior.
//! - As páginas de cada arquivo são remontadas na ordem; o arquivo é gravado quando
//!   a última chega.
//! - Erro numa página não derruba o arquivo; erro num arquivo não derruba o lote.
//! - Cancelar: o leitor para, os workers descartam o que falta e nenhum arquivo
//!   parcial é gravado (o estado fica PROCESSANDO e o arquivo é refeito depois).

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, mpsc};
use std::time::Instant;

use anyhow::{Result, bail};
use pdfium_render::prelude::Pdfium;

use crate::lote::{Contexto, Evento, Item, Plano, Registro, ResultadoArquivo, Totais};
use crate::ocr::{Imagem, OcrEngine};
use crate::pipeline::{self, Opcoes, Pagina, Resumo};
use crate::retomada::{self, Retomada};

/// Entrega de uma página pelo leitor: (índice, total de páginas, `None` se já tem
/// texto ou a imagem renderizada). Devolve `false` para parar (cancelamento).
pub type Entregar<'a> = dyn FnMut(usize, usize, Option<Result<Imagem>>) -> bool + 'a;

/// As três etapas, separadas para o executor poder ser testado sem pdfium/Tesseract.
pub struct Etapas<'e> {
    /// Lê o arquivo e entrega as páginas na ordem, menos as que `pular` indicar
    /// (já vieram da retomada); devolve os bytes do PDF e o total de páginas.
    /// Roda na thread do leitor.
    #[allow(clippy::type_complexity)]
    pub ler: Box<
        dyn FnMut(&Item, &dyn Fn(usize) -> bool, &mut Entregar) -> Result<(Vec<u8>, usize)>
            + Send
            + 'e,
    >,
    /// Um motor por worker (o nº de workers é o tamanho deste vetor).
    pub motores: Vec<Box<dyn OcrEngine + 'e>>,
    pub idioma: String,
    /// Junta as páginas e grava a saída. Roda no coordenador.
    #[allow(clippy::type_complexity)]
    pub montar: Box<dyn FnMut(&Item, Vec<u8>, Vec<Pagina>) -> Result<ResultadoArquivo> + 'e>,
    /// Retomada por página: motor/modelo/dpi (entra na chave). `None` desliga.
    pub retomada: Option<String>,
}

/// Etapas reais: pdfium + um motor de OCR por worker.
pub fn etapas<'e>(
    pdfium: &'e Pdfium,
    motores: Vec<Box<dyn OcrEngine + 'e>>,
    op: Opcoes,
    retomada: Option<String>,
) -> Etapas<'e> {
    let pdfa = op.pdfa;
    Etapas {
        idioma: op.idioma.clone(),
        motores,
        retomada,
        ler: Box::new(move |item, pular, entregar| {
            let bytes = std::fs::read(&item.arquivo.origem)?;
            let total = pipeline::renderizar_paginas(pdfium, &bytes, &op, pular, &mut *entregar)?;
            Ok((bytes, total))
        }),
        montar: Box::new(move |item, bytes, paginas| {
            let resumo = pipeline::montar(&bytes, paginas, &item.arquivo.destino, pdfa)?;
            resultado_do_resumo(resumo, &item.arquivo.destino)
        }),
    }
}

/// Nenhuma página reconhecida e alguma falhou: erro do arquivo (fica na Entrada e
/// conta tentativa, em vez de ir para o backup sem texto). Senão, OK com a lista.
pub fn resultado_do_resumo(r: Resumo, destino: &std::path::Path) -> Result<ResultadoArquivo> {
    if r.com_ocr == 0 && !r.erros.is_empty() {
        let _ = std::fs::remove_file(destino);
        bail!(
            "OCR falhou em todas as páginas (página {}: {})",
            r.erros[0].0,
            r.erros[0].1
        );
    }
    Ok(ResultadoArquivo {
        avisos: r.avisos,
        notas: r.notas,
        erros_pagina: r.erros,
    })
}

struct Trabalho {
    arq: usize,
    pag: usize,
    img: Imagem,
}

enum Msg {
    Inicio(usize),
    Pagina {
        arq: usize,
        pag: usize,
        r: Pagina,
        /// false = veio da retomada (já está guardada)
        nova: bool,
    },
    Lido {
        arq: usize,
        r: Result<(Vec<u8>, usize)>,
    },
    Cancelado(usize),
}

/// Arquivo em andamento no coordenador.
struct Aberto {
    inicio: Instant,
    paginas: HashMap<usize, Pagina>,
    lido: Option<(Vec<u8>, usize)>,
    contadas: usize,
    retomada: Option<Retomada>,
}

/// Executa o plano em paralelo. Devolve os totais e se foi cancelado.
pub fn executar(
    ctx: Contexto,
    plano: &Plano,
    etapas: Etapas,
    cancelar: &AtomicBool,
    eventos: &mut dyn FnMut(Evento),
) -> (Totais, bool) {
    let Etapas {
        mut ler,
        motores,
        idioma,
        mut montar,
        retomada,
    } = etapas;
    let pasta_retomada = ctx.pastas.logs.join("retomada");
    if retomada.is_some() {
        retomada::limpar_antigas(&pasta_retomada);
    }
    let abrir_retomada = |item: &Item| {
        retomada
            .as_deref()
            .and_then(|a| Retomada::abrir(&pasta_retomada, &item.arquivo.origem, a))
    };
    let mut reg = Registro::new(ctx);
    let n = plano.itens.len();
    let total_lote = plano.paginas_a_processar;
    for (idx, item) in plano.itens.iter().enumerate() {
        if !item.processa {
            reg.ignorar(idx + 1, n, item, eventos);
        }
    }
    let a_fazer: Vec<usize> = (0..n).filter(|&i| plano.itens[i].processa).collect();
    if a_fazer.is_empty() {
        return (reg.finalizar(false), false);
    }

    let workers = motores.len().max(1);
    let (tx, rx) = mpsc::channel::<Msg>();
    let (fila_tx, fila_rx) = mpsc::sync_channel::<Trabalho>(workers);
    let fila_rx = Mutex::new(fila_rx);
    let mut cancelado = false;

    std::thread::scope(|s| {
        // leitor (pdfium)
        let tx_leitor = tx.clone();
        let itens = &plano.itens;
        s.spawn(move || {
            for arq in a_fazer {
                if cancelar.load(Ordering::Relaxed) {
                    break;
                }
                let _ = tx_leitor.send(Msg::Inicio(arq));
                // páginas reconhecidas antes de uma queda vão direto ao coordenador
                let prontas: HashSet<usize> = match abrir_retomada(&itens[arq]) {
                    Some(r) => r
                        .paginas()
                        .into_iter()
                        .map(|(pag, r)| {
                            let _ = tx_leitor.send(Msg::Pagina {
                                arq,
                                pag,
                                r,
                                nova: false,
                            });
                            pag
                        })
                        .collect(),
                    None => HashSet::new(),
                };
                let mut parou = false;
                let r = ler(
                    &itens[arq],
                    &|pag| prontas.contains(&pag),
                    &mut |pag, _total, img| {
                        if cancelar.load(Ordering::Relaxed) {
                            parou = true;
                            return false;
                        }
                        match img {
                            None => {
                                let _ = tx_leitor.send(Msg::Pagina {
                                    arq,
                                    pag,
                                    r: Pagina::ComTexto,
                                    nova: false,
                                });
                            }
                            Some(Err(e)) => {
                                let r = Pagina::Erro(format!("{e:#}"));
                                let _ = tx_leitor.send(Msg::Pagina {
                                    arq,
                                    pag,
                                    r,
                                    nova: false,
                                });
                            }
                            // bloqueia quando a fila está cheia: é o controle de RAM
                            Some(Ok(img)) => {
                                if fila_tx.send(Trabalho { arq, pag, img }).is_err() {
                                    parou = true;
                                    return false;
                                }
                            }
                        }
                        true
                    },
                );
                if parou {
                    let _ = tx_leitor.send(Msg::Cancelado(arq));
                    break;
                }
                let _ = tx_leitor.send(Msg::Lido { arq, r });
            }
            // fila_tx sai de escopo aqui: os workers terminam quando ela esvazia
        });

        // workers (um motor cada)
        for mut motor in motores {
            let tx_worker = tx.clone();
            let fila_rx = &fila_rx;
            let idioma = &idioma;
            s.spawn(move || {
                loop {
                    let trabalho = fila_rx.lock().unwrap_or_else(|e| e.into_inner()).recv();
                    let Ok(Trabalho { arq, pag, img }) = trabalho else {
                        break;
                    };
                    if cancelar.load(Ordering::Relaxed) {
                        continue; // descarta o que falta
                    }
                    let r = pipeline::reconhecer(motor.as_mut(), Ok(img), idioma);
                    let m = Msg::Pagina {
                        arq,
                        pag,
                        r,
                        nova: true,
                    };
                    if tx_worker.send(m).is_err() {
                        break;
                    }
                }
            });
        }
        drop(tx); // o loop abaixo acaba quando leitor e workers terminarem

        // coordenador: montador por arquivo + escritor único
        let mut abertos: HashMap<usize, Aberto> = HashMap::new();
        let mut feitas = 0usize;
        for msg in rx {
            let arq = match msg {
                Msg::Inicio(arq) => {
                    reg.iniciar(arq + 1, n, &plano.itens[arq], eventos);
                    abertos.insert(
                        arq,
                        Aberto {
                            inicio: Instant::now(),
                            paginas: HashMap::new(),
                            lido: None,
                            contadas: 0,
                            retomada: abrir_retomada(&plano.itens[arq]),
                        },
                    );
                    continue;
                }
                Msg::Cancelado(arq) => {
                    cancelado = true;
                    abertos.remove(&arq);
                    continue;
                }
                Msg::Pagina { arq, pag, r, nova } => {
                    let Some(a) = abertos.get_mut(&arq) else {
                        continue;
                    };
                    if nova && let Some(ret) = &a.retomada {
                        ret.gravar(pag, &r);
                    }
                    a.paginas.insert(pag, r);
                    a.contadas += 1;
                    feitas += 1;
                    let item = &plano.itens[arq];
                    eventos(Evento::ProgressoArquivo {
                        item,
                        feitas: a.contadas.min(item.paginas),
                        total: item.paginas,
                    });
                    eventos(Evento::Pagina {
                        feitas_lote: feitas.min(total_lote),
                        total_lote,
                    });
                    arq
                }
                Msg::Lido { arq, r } => {
                    let Some(a) = abertos.get_mut(&arq) else {
                        continue;
                    };
                    match r {
                        Ok(lido) => a.lido = Some(lido),
                        Err(e) => {
                            let a = abertos.remove(&arq).unwrap();
                            if let Some(ret) = &a.retomada {
                                ret.apagar();
                            }
                            let item = &plano.itens[arq];
                            feitas += item.paginas.saturating_sub(a.contadas);
                            eventos(Evento::Pagina {
                                feitas_lote: feitas.min(total_lote),
                                total_lote,
                            });
                            reg.concluir(item, Err(e), a.inicio.elapsed().as_secs_f64(), eventos);
                            continue;
                        }
                    }
                    arq
                }
            };
            // arquivo completo? (todas as páginas chegaram depois do leitor terminar)
            let completo = abertos.get(&arq).is_some_and(|a| {
                a.lido
                    .as_ref()
                    .is_some_and(|(_, total)| a.paginas.len() == *total)
            });
            if completo {
                let mut a = abertos.remove(&arq).unwrap();
                let (bytes, total) = a.lido.take().unwrap();
                let item = &plano.itens[arq];
                feitas += item.paginas.saturating_sub(a.contadas);
                eventos(Evento::Pagina {
                    feitas_lote: feitas.min(total_lote),
                    total_lote,
                });
                let paginas: Vec<Pagina> =
                    (0..total).map(|i| a.paginas.remove(&i).unwrap()).collect();
                let resultado = montar(item, bytes, paginas);
                if let Some(ret) = &a.retomada {
                    ret.apagar();
                }
                reg.concluir(item, resultado, a.inicio.elapsed().as_secs_f64(), eventos);
            }
        }
        // o que sobrou aberto foi interrompido pelo cancelamento: não grava nada
        if !abertos.is_empty() {
            cancelado = true;
        }
    });
    let cancelado = cancelado || cancelar.load(Ordering::Relaxed);
    (reg.finalizar(cancelado), cancelado)
}

#[cfg(test)]
mod testes {
    use super::*;
    use crate::config::Config;
    use crate::estado::{self, Estado};
    use crate::log::Logger;
    use crate::lote::{self, Pastas};
    use crate::ocr::Palavra;
    use crate::relatorio::Relatorio;
    use std::fs;
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::atomic::AtomicUsize;
    use std::time::Duration;

    /// Motor falso: devolve uma palavra com o valor do 1º pixel (= nº da página),
    /// demora um pouco e falha se o pixel for 99.
    struct Falso {
        vivos: Arc<AtomicUsize>,
    }
    impl OcrEngine for Falso {
        fn reconhecer(&mut self, img: &Imagem, _idioma: &str) -> Result<Vec<Palavra>> {
            std::thread::sleep(Duration::from_millis(20));
            self.vivos.fetch_sub(1, Ordering::SeqCst);
            if img.dados[0] == 99 {
                bail!("falha no OCR");
            }
            Ok(vec![Palavra {
                texto: format!("p{}", img.dados[0]),
                bbox: [0.0; 4],
                confianca: 90.0,
            }])
        }
    }

    fn imagem(v: u8) -> Imagem {
        Imagem {
            dados: vec![v; 4],
            largura: 2,
            altura: 2,
            bytes_por_pixel: 1,
            bytes_por_linha: 2,
            dpi: 300,
        }
    }

    struct Amb {
        base: PathBuf,
        cfg: Config,
        pastas: Pastas,
    }

    fn amb(nome: &str) -> Amb {
        let base = std::env::temp_dir().join(format!("ocrpdfa-par-{nome}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let cfg = Config::de_texto(
            &base,
            "[GERAL]\nEntrada=Entrada\nSaida=Saida\nIdioma=por\nJobs=0\nOutputType=pdfa\n",
        )
        .unwrap();
        let pastas = Pastas::new(&base, &cfg);
        pastas.criar().unwrap();
        fs::create_dir_all(&pastas.entrada).unwrap();
        Amb { base, cfg, pastas }
    }

    /// Arquivo "PDF" falso: cada byte é uma página; 0 = já tem texto, 98 = erro de
    /// renderização, 99 = erro de OCR; "quebrado" no nome = não abre.
    fn rodar(
        a: &Amb,
        workers: usize,
        cancelar_apos: Option<usize>,
    ) -> (Totais, bool, Vec<String>, usize, usize) {
        let (mut est, _) = Estado::abrir(&a.pastas.estado()).unwrap();
        let logger = Logger::new(&a.pastas.log());
        let rel = Relatorio::new(&a.pastas.csv(), &a.pastas.xlsx()).unwrap();
        let plano = lote::planejar(&a.cfg, &a.pastas, &est, &|p| {
            fs::read(p).ok().map(|b| b.len())
        });
        let vivos = Arc::new(AtomicUsize::new(0));
        let pico = Arc::new(AtomicUsize::new(0));
        let cancelar = AtomicBool::new(false);
        let entregues = AtomicUsize::new(0);
        let (v2, p2) = (vivos.clone(), pico.clone());
        let etapas = Etapas {
            ler: Box::new(|item, pular, entregar| {
                let bytes = fs::read(&item.arquivo.origem)?;
                if item.arquivo.relativo.to_string_lossy().contains("quebrado") {
                    bail!("o arquivo não é um PDF válido ou está corrompido");
                }
                for (i, b) in bytes.iter().enumerate() {
                    if pular(i) {
                        continue;
                    }
                    let img = match b {
                        0 => None,
                        98 => Some(Err(anyhow::anyhow!("falha ao renderizar"))),
                        v => {
                            let agora = v2.fetch_add(1, Ordering::SeqCst) + 1;
                            p2.fetch_max(agora, Ordering::SeqCst);
                            Some(Ok(imagem(*v)))
                        }
                    };
                    if !entregar(i, bytes.len(), img) {
                        return Ok((bytes, 0));
                    }
                    let e = entregues.fetch_add(1, Ordering::SeqCst) + 1;
                    if cancelar_apos == Some(e) {
                        cancelar.store(true, Ordering::SeqCst);
                    }
                }
                Ok((bytes.clone(), bytes.len()))
            }),
            motores: (0..workers)
                .map(|_| {
                    Box::new(Falso {
                        vivos: vivos.clone(),
                    }) as Box<dyn OcrEngine>
                })
                .collect(),
            idioma: "por".into(),
            retomada: Some("teste".into()),
            montar: Box::new(|item, bytes, paginas| {
                // grava o texto reconhecido em ordem, para conferir a remontagem
                let texto: Vec<String> = paginas
                    .iter()
                    .map(|p| match p {
                        Pagina::ComTexto => "texto".into(),
                        Pagina::Ocr { palavras, .. } => palavras[0].texto.clone(),
                        Pagina::Erro(e) => format!("erro({e})"),
                    })
                    .collect();
                assert_eq!(texto.len(), bytes.len());
                fs::create_dir_all(item.arquivo.destino.parent().unwrap())?;
                fs::write(&item.arquivo.destino, texto.join(" "))?;
                let erros = paginas
                    .iter()
                    .enumerate()
                    .filter_map(|(i, p)| match p {
                        Pagina::Erro(e) => Some((i + 1, e.clone())),
                        _ => None,
                    })
                    .collect();
                Ok(ResultadoArquivo {
                    erros_pagina: erros,
                    ..Default::default()
                })
            }),
        };
        let mut tela = Vec::new();
        let ctx = lote::Contexto {
            cfg: &a.cfg,
            pastas: &a.pastas,
            estado: &mut est,
            logger: &logger,
            relatorio: &rel,
        };
        let (t, canc) = executar(ctx, &plano, etapas, &cancelar, &mut |e| match e {
            Evento::Concluido { item, .. } => {
                tela.push(format!("ok {}", item.arquivo.relativo.display()))
            }
            Evento::Falhou { item, erro, .. } => {
                tela.push(format!("erro {} {erro}", item.arquivo.relativo.display()))
            }
            _ => {}
        });
        let n = entregues.load(Ordering::SeqCst);
        (t, canc, tela, pico.load(Ordering::SeqCst), n)
    }

    fn ler_saida(a: &Amb, nome: &str) -> String {
        fs::read_to_string(a.pastas.saida.join(nome)).unwrap()
    }

    #[test]
    fn paginas_remontadas_em_ordem_com_erros_isolados() {
        let a = amb("ordem");
        let e = &a.pastas.entrada;
        let grande: Vec<u8> = (1..=40).collect();
        fs::write(e.join("grande.pdf"), &grande).unwrap();
        fs::write(e.join("misto.pdf"), [5, 0, 98, 99, 7]).unwrap();
        fs::write(e.join("quebrado.pdf"), [1, 2]).unwrap();
        fs::write(e.join("vazio.pdf"), [0u8; 0]).unwrap();

        let (t, canc, tela, pico, _) = rodar(&a, 4, None);
        assert!(!canc);
        assert_eq!((t.processados, t.erros), (3, 1), "{tela:?}");
        let esperado: Vec<String> = (1..=40).map(|i| format!("p{i}")).collect();
        assert_eq!(ler_saida(&a, "grande.pdf"), esperado.join(" "));
        assert!(
            !a.pastas.saida.join("misto.pdf").exists(),
            "página com erro: _CONFERIR"
        );
        assert_eq!(
            ler_saida(&a, "misto_CONFERIR.pdf"),
            "p5 texto erro(falha ao renderizar) erro(falha no OCR) p7"
        );
        assert_eq!(ler_saida(&a, "vazio.pdf"), "");
        assert!(
            tela.iter()
                .any(|l| l.starts_with("erro quebrado.pdf o arquivo não é"))
        );
        // fila limitada: nunca mais que 2 × workers + 1 imagens vivas
        assert!(pico <= 2 * 4 + 1, "pico de imagens vivas: {pico}");

        // estado/relatório pelo escritor único
        let (est, _) = Estado::abrir(&a.pastas.estado()).unwrap();
        let chave = |n: &str| e.join(n).to_string_lossy().into_owned();
        assert_eq!(est.status(&chave("quebrado.pdf")), estado::ERRO);
        assert_eq!(est.status(&chave("misto.pdf")), estado::OK);
        assert!(a.pastas.backup.join("grande.pdf").is_file());
        let csv = fs::read_to_string(a.pastas.csv()).unwrap();
        assert!(csv.contains("página 3: falha ao renderizar; página 4: falha no OCR"));
        assert_eq!(csv.matches("\r\n").count(), 1 + 4);
        fs::remove_dir_all(&a.base).unwrap();
    }

    #[test]
    fn um_worker_da_o_mesmo_resultado() {
        let a = amb("um");
        fs::write(a.pastas.entrada.join("a.pdf"), [3, 1, 2]).unwrap();
        let (t, _, _, pico, _) = rodar(&a, 1, None);
        assert_eq!(t.processados, 1);
        assert_eq!(ler_saida(&a, "a.pdf"), "p3 p1 p2");
        assert!(pico <= 3);
        fs::remove_dir_all(&a.base).unwrap();
    }

    #[test]
    fn cancelar_nao_grava_arquivo_parcial() {
        let a = amb("cancelar");
        fs::write(a.pastas.entrada.join("a.pdf"), [1, 2]).unwrap();
        let grande: Vec<u8> = (1..=60).collect();
        fs::write(a.pastas.entrada.join("b.pdf"), &grande).unwrap();
        // cancela no meio do b.pdf (a.pdf, menor, vem antes e termina)
        let (t, canc, _, _, _) = rodar(&a, 2, Some(10));
        assert!(canc);
        assert_eq!((t.processados, t.erros), (1, 0));
        assert!(
            !a.pastas.saida.join("b.pdf").exists(),
            "nada parcial na Saida"
        );
        assert!(
            a.pastas.entrada.join("b.pdf").is_file(),
            "original fica na Entrada"
        );
        let (est, _) = Estado::abrir(&a.pastas.estado()).unwrap();
        let b = a
            .pastas
            .entrada
            .join("b.pdf")
            .to_string_lossy()
            .into_owned();
        assert_eq!(
            (est.status(&b), est.tentativas(&b)),
            (estado::PROCESSANDO, 0)
        );
        let log = fs::read_to_string(a.pastas.log()).unwrap();
        assert!(log.contains("\"cancelado\": true"));
        fs::remove_dir_all(&a.base).unwrap();
    }

    #[test]
    fn depois_de_interromper_continua_da_pagina_onde_parou() {
        let a = amb("retomar");
        let grande: Vec<u8> = (1..=60).collect();
        fs::write(a.pastas.entrada.join("b.pdf"), &grande).unwrap();
        // 1ª vez: interrompe (como queda de energia ou janela fechada) no meio
        let (t, canc, _, _, lidas1) = rodar(&a, 2, Some(25));
        assert!(canc && t.processados == 0);
        assert!(!a.pastas.saida.join("b.pdf").exists());
        let retomada = a.pastas.logs.join("retomada");
        let guardadas = fs::read_dir(&retomada)
            .unwrap()
            .flatten()
            .map(|d| fs::read_dir(d.path()).unwrap().count())
            .sum::<usize>();
        assert!(guardadas >= 20, "páginas guardadas: {guardadas}");

        // 2ª vez: só as que faltam passam pelo OCR, e o PDF sai inteiro e em ordem
        let (t, canc, _, _, lidas2) = rodar(&a, 2, None);
        assert!(!canc && t.processados == 1);
        assert_eq!(lidas2, 60 - guardadas, "1ª vez leu {lidas1}");
        let esperado: Vec<String> = (1..=60).map(|i| format!("p{i}")).collect();
        assert_eq!(ler_saida(&a, "b.pdf"), esperado.join(" "));
        assert_eq!(
            fs::read_dir(&retomada).unwrap().count(),
            0,
            "retomada apagada no fim"
        );
        fs::remove_dir_all(&a.base).unwrap();
    }
}
