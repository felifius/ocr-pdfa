//! Modo Máximo: PaddleOCR (PP-OCRv6 small: detecção de linhas + reconhecimento)
//! em ONNX, pelo ONNX Runtime carregado dinamicamente (`onnxruntime.dll` ao lado
//! do exe). Pré e pós-processamento iguais aos do RapidOCR 3.10, a referência
//! usada no benchmark, sem OpenCV:
//!
//! 1. detecção: página reduzida para no máximo 2000 px no lado maior (múltiplos de
//!    32) → mapa de probabilidade de texto → componentes conexos → retângulo de
//!    área mínima de cada um → "unclip" (alarga o retângulo, como o DB faz);
//! 2. reconhecimento: cada linha é recortada da imagem em resolução cheia direto
//!    para 48 px de altura, em lotes de 6 → CTC guloso → texto e confiança;
//! 3. palavras: as colunas do CTC dão a posição de cada letra na linha, e daí a
//!    caixa de cada palavra (o Paddle devolve linhas, a camada de texto quer palavras).

use std::path::Path;
use std::sync::OnceLock;

use anyhow::{Context, Result, anyhow, ensure};
use ort::environment::Environment;
use ort::ep;
use ort::session::Session;
use ort::session::builder::GraphOptimizationLevel;
use ort::value::Tensor;

use super::tesseract::Tesseract;
use super::{Imagem, OcrEngine, Palavra};

/// Lado maior da imagem entregue à detecção (o `max_side_len` do RapidOCR).
const DET_LADO_MAX: u32 = 2000;
const DET_LIMIAR: f32 = 0.3;
const DET_LIMIAR_CAIXA: f32 = 0.5;
const DET_UNCLIP: f32 = 1.6;
const DET_MAX_CANDIDATOS: usize = 1000;
const DET_LADO_MIN: f32 = 3.0;
const REC_ALTURA: usize = 48;
const REC_PROPORCAO_MIN: f32 = 320.0 / 48.0;
const REC_LOTE: usize = 6;
/// Linhas com confiança menor que esta são descartadas (o `text_score` do RapidOCR).
const REC_LIMIAR_TEXTO: f32 = 0.5;

pub fn nome_biblioteca() -> &'static str {
    if cfg!(windows) {
        "onnxruntime.dll"
    } else if cfg!(target_os = "macos") {
        "libonnxruntime.dylib"
    } else {
        "libonnxruntime.so"
    }
}

/// Onde procurar o `onnxruntime.dll`: a pasta do exe.
pub fn pasta_padrao() -> std::path::PathBuf {
    crate::bibliotecas::pasta(&crate::bibliotecas::pasta_exe())
}

static AMBIENTE: OnceLock<std::result::Result<Environment, String>> = OnceLock::new();

/// Carrega o ONNX Runtime da `pasta` (uma vez por processo; chamadas seguintes
/// devolvem o mesmo resultado).
pub fn iniciar(pasta: &Path) -> Result<()> {
    ambiente(pasta).map(|_| ())
}

fn ambiente(pasta: &Path) -> Result<&'static Environment> {
    AMBIENTE
        .get_or_init(|| {
            let caminho = pasta.join(nome_biblioteca());
            if !caminho.is_file() {
                return Err(format!("{} não encontrado", caminho.display()));
            }
            ort::init_from(&caminho)
                .map_err(|e| format!("{e}"))?
                .with_name("ocr-pdfa")
                .build()
                .map_err(|e| format!("{e}"))
        })
        .as_ref()
        .map_err(|e| anyhow!("ONNX Runtime: {e}"))
}

fn sessao(env: &Environment, modelo: &[u8]) -> Result<Session> {
    let erro = |e: ort::Error<_>| anyhow!("{e}");
    Session::builder(env)
        .map_err(|e| anyhow!("{e}"))?
        // o paralelismo é entre páginas (um motor por worker)
        .with_intra_threads(1)
        .map_err(erro)?
        .with_inter_threads(1)
        .map_err(erro)?
        .with_optimization_level(GraphOptimizationLevel::All)
        .map_err(erro)?
        // sem a arena e o "memory pattern" a memória volta ao sistema depois de cada
        // página, em vez de ficar presa no pico: ~0,7 GB por worker em vez de ~1,4 GB,
        // ao custo de ~20% de tempo (medido; ver docs/benchmark.md)
        .with_execution_providers([ep::CPU::default().with_arena_allocator(false).build()])
        .map_err(erro)?
        .with_memory_pattern(false)
        .map_err(erro)?
        .commit_from_memory(modelo)
        .map_err(|e| anyhow!("{e}"))
}

/// Linha reconhecida (o que o Paddle devolve), já com as palavras.
#[derive(Debug, Clone)]
pub struct Linha {
    pub texto: String,
    pub confianca: f32,
    pub palavras: Vec<Palavra>,
}

pub struct Paddle {
    det: Session,
    rec: Session,
    /// Índice 0 = branco do CTC; o último é o espaço.
    caracteres: Vec<String>,
}

impl Paddle {
    /// `pasta` = onde está o `onnxruntime.dll`. Os modelos vêm da memória.
    pub fn new(pasta: &Path, det: &[u8], rec: &[u8]) -> Result<Self> {
        let env = ambiente(pasta)?;
        let det = sessao(env, det).context("carregando o modelo de detecção")?;
        let rec = sessao(env, rec).context("carregando o modelo de reconhecimento")?;
        // o dicionário vem embutido no próprio modelo (metadado "character")
        let lista = rec
            .metadata()
            .map_err(|e| anyhow!("{e}"))?
            .custom("character")
            .context("o modelo de reconhecimento não traz o dicionário")?;
        let mut caracteres = vec![String::new()];
        caracteres.extend(lista.split('\n').map(str::to_owned));
        caracteres.push(" ".into());
        Ok(Self {
            det,
            rec,
            caracteres,
        })
    }

    /// Linhas da página, em ordem de leitura, com confiança de 0 a 1. Inclui as
    /// de confiança baixa (quem chama decide); as vazias ficam de fora.
    pub fn linhas(&mut self, img: &Imagem) -> Result<Vec<Linha>> {
        let cinza = Cinza::de(img)?;
        let caixas = self.detectar(&cinza)?;
        self.reconhecer_linhas(&cinza, &caixas)
    }

    fn detectar(&mut self, img: &Cinza) -> Result<Vec<Quad>> {
        let (w, h) = (img.largura as f32, img.altura as f32);
        let escala = (DET_LADO_MAX as f32 / w.max(h)).min(1.0);
        let multiplo = |v: f32| (((v * escala) / 32.0).round() as usize * 32).max(32);
        let (dw, dh) = (multiplo(w), multiplo(h));

        let reduzida = img.redimensionar(dw, dh);
        let plano: Vec<f32> = reduzida.iter().map(|&p| p as f32 / 127.5 - 1.0).collect();
        let mut entrada = Vec::with_capacity(plano.len() * 3);
        for _ in 0..3 {
            entrada.extend_from_slice(&plano);
        }
        let tensor = Tensor::from_array(([1usize, 3, dh, dw], entrada))?;
        let saidas = self.det.run(ort::inputs![tensor])?;
        let (forma, prob) = saidas[0].try_extract_tensor::<f32>()?;
        ensure!(
            forma.len() == 4 && forma[2] as usize == dh && forma[3] as usize == dw,
            "saída inesperada da detecção: {:?}",
            &forma[..]
        );
        let mut caixas = caixas_do_mapa(prob, dw, dh);
        // de volta para as coordenadas da imagem cheia
        let (fx, fy) = (w / dw as f32, h / dh as f32);
        for q in &mut caixas {
            for p in q.iter_mut() {
                p.0 = (p.0 * fx).round().clamp(0.0, w - 1.0);
                p.1 = (p.1 * fy).round().clamp(0.0, h - 1.0);
            }
        }
        caixas.retain(|q| dist(q[0], q[1]) > 3.0 && dist(q[0], q[3]) > 3.0);
        ordenar_caixas(&mut caixas, fy);
        Ok(caixas)
    }

    fn reconhecer_linhas(&mut self, img: &Cinza, caixas: &[Quad]) -> Result<Vec<Linha>> {
        // recorte orientado: largura ao longo da linha, altura perpendicular
        let recortes: Vec<(Quad, f32, f32)> = caixas
            .iter()
            .map(|q| {
                let cw = dist(q[0], q[1]).max(dist(q[3], q[2])).floor();
                let ch = dist(q[0], q[3]).max(dist(q[1], q[2])).floor();
                if ch / cw.max(1.0) >= 1.5 {
                    // texto vertical: gira 90° (como o np.rot90 do RapidOCR)
                    ([q[1], q[2], q[3], q[0]], ch, cw)
                } else {
                    (*q, cw, ch)
                }
            })
            .collect();
        let mut ordem: Vec<usize> = (0..recortes.len()).collect();
        let proporcao = |i: usize| recortes[i].1 / recortes[i].2.max(1.0);
        ordem.sort_by(|&a, &b| proporcao(a).total_cmp(&proporcao(b)));

        let mut linhas: Vec<Option<Linha>> = vec![None; recortes.len()];
        for lote in ordem.chunks(REC_LOTE) {
            let max_prop = lote
                .iter()
                .map(|&i| proporcao(i))
                .fold(REC_PROPORCAO_MIN, f32::max);
            let largura = (REC_ALTURA as f32 * max_prop) as usize;
            let mut entrada = vec![0f32; lote.len() * 3 * REC_ALTURA * largura];
            let mut usadas = Vec::with_capacity(lote.len());
            for (b, &i) in lote.iter().enumerate() {
                let (q, _, _) = recortes[i];
                let lw = ((REC_ALTURA as f32 * proporcao(i)).ceil() as usize).clamp(1, largura);
                let pix = img.recortar(&q, lw, REC_ALTURA);
                let base = b * 3 * REC_ALTURA * largura;
                for c in 0..3 {
                    for y in 0..REC_ALTURA {
                        let ini = base + (c * REC_ALTURA + y) * largura;
                        for x in 0..lw {
                            entrada[ini + x] = pix[y * lw + x] / 127.5 - 1.0;
                        }
                    }
                }
                usadas.push(lw);
            }
            let tensor = Tensor::from_array(([lote.len(), 3, REC_ALTURA, largura], entrada))?;
            let saidas = self.rec.run(ort::inputs![tensor])?;
            let (forma, prob) = saidas[0].try_extract_tensor::<f32>()?;
            ensure!(
                forma.len() == 3 && forma[2] as usize == self.caracteres.len(),
                "saída inesperada do reconhecimento: {:?} (dicionário com {})",
                &forma[..],
                self.caracteres.len()
            );
            let (passos, classes) = (forma[1] as usize, forma[2] as usize);
            for (b, &i) in lote.iter().enumerate() {
                let probs = &prob[b * passos * classes..(b + 1) * passos * classes];
                // passos que correspondem à parte útil (o resto é preenchimento)
                let passos_uteis = passos as f32 * usadas[b] as f32 / largura as f32;
                let (q, cw, _) = recortes[i];
                linhas[i] = decodificar(
                    &self.caracteres,
                    probs,
                    passos,
                    classes,
                    passos_uteis,
                    &q,
                    cw,
                );
            }
        }
        Ok(linhas.into_iter().flatten().collect())
    }
}

/// CTC guloso (sem repetir, sem branco) + caixas das palavras.
#[allow(clippy::too_many_arguments)]
fn decodificar(
    caracteres: &[String],
    probs: &[f32],
    passos: usize,
    classes: usize,
    passos_uteis: f32,
    q: &Quad,
    largura_recorte: f32,
) -> Option<Linha> {
    let mut letras: Vec<(usize, &str, f32)> = Vec::new(); // (coluna, letra, prob)
    let mut anterior = usize::MAX;
    for t in 0..passos {
        let linha = &probs[t * classes..(t + 1) * classes];
        let (idx, p) = linha
            .iter()
            .enumerate()
            .fold((0, f32::MIN), |m, (i, &v)| if v > m.1 { (i, v) } else { m });
        if idx != 0 && idx != anterior {
            letras.push((t, &caracteres[idx], p));
        }
        anterior = idx;
    }
    let texto: String = letras.iter().map(|l| l.1).collect();
    if texto.trim().is_empty() {
        return None;
    }
    let confianca = letras.iter().map(|l| l.2).sum::<f32>() / letras.len() as f32;

    // palavras: separadas por espaço ou por um salto grande entre colunas
    let mut grupos: Vec<Vec<(usize, &str, f32)>> = Vec::new();
    let mut atual: Vec<(usize, &str, f32)> = Vec::new();
    let mut col_anterior: Option<usize> = None;
    for &l in &letras {
        if l.1.trim().is_empty() {
            if !atual.is_empty() {
                grupos.push(std::mem::take(&mut atual));
            }
        } else {
            if col_anterior.is_some_and(|c| l.0 - c > 5) && !atual.is_empty() {
                grupos.push(std::mem::take(&mut atual));
            }
            atual.push(l);
        }
        col_anterior = Some(l.0);
    }
    if !atual.is_empty() {
        grupos.push(atual);
    }
    let largura_coluna = largura_recorte / passos_uteis.max(1.0);
    let larguras: Vec<f32> = grupos
        .iter()
        .filter(|g| g.len() > 1)
        .map(|g| (g[g.len() - 1].0 - g[0].0) as f32 * largura_coluna / (g.len() - 1) as f32)
        .collect();
    let largura_letra = if larguras.is_empty() {
        largura_recorte / texto.chars().count() as f32
    } else {
        larguras.iter().sum::<f32>() / larguras.len() as f32
    };
    let palavras = grupos
        .iter()
        .map(|g| {
            let x0 = ((g[0].0 as f32 + 0.5) * largura_coluna - largura_letra / 2.0).max(0.0);
            let x1 = ((g[g.len() - 1].0 as f32 + 0.5) * largura_coluna + largura_letra / 2.0)
                .min(largura_recorte);
            let (u0, u1) = (x0 / largura_recorte, x1 / largura_recorte);
            let cantos = [
                ponto_no_quad(q, u0, 0.0),
                ponto_no_quad(q, u1, 0.0),
                ponto_no_quad(q, u0, 1.0),
                ponto_no_quad(q, u1, 1.0),
            ];
            let (mut l, mut t, mut r, mut b) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
            for (x, y) in cantos {
                l = l.min(x);
                t = t.min(y);
                r = r.max(x);
                b = b.max(y);
            }
            Palavra {
                texto: g.iter().map(|x| x.1).collect(),
                bbox: [l, t, r, b],
                confianca: 100.0 * g.iter().map(|x| x.2).sum::<f32>() / g.len() as f32,
            }
        })
        .collect();
    Some(Linha {
        texto,
        confianca,
        palavras,
    })
}

impl OcrEngine for Paddle {
    fn reconhecer(&mut self, img: &Imagem, _idioma: &str) -> Result<Vec<Palavra>> {
        Ok(so_confiaveis(self.linhas(img)?))
    }
}

/// Abaixo desta confiança média (0 a 1) a página é refeita com o Tesseract.
/// Baixo de propósito: no benchmark o Paddle errou menos que o Tesseract em todas
/// as páginas, mesmo com confiança de 0,86 (18% de erro contra 100%); abaixo de
/// 0,5 os dois falham. Ver docs/benchmark.md.
pub const LIMIAR_RESERVA: f32 = 0.5;

/// O motor do modo Máximo: PaddleOCR, e o Tesseract (carregado só quando preciso)
/// para a página em que o Paddle falha, fica com confiança baixa ou não acha texto.
pub struct Maximo {
    paddle: Paddle,
    reserva_modelo: &'static [u8],
    reserva: Option<Tesseract>,
    aviso: Option<String>,
}

impl Maximo {
    pub fn new(pasta_ort: &Path, reserva_modelo: &'static [u8]) -> Result<Self> {
        Ok(Self {
            paddle: Paddle::new(
                pasta_ort,
                crate::MODELO_PADDLE_DET,
                crate::MODELO_PADDLE_REC,
            )?,
            reserva_modelo,
            reserva: None,
            aviso: None,
        })
    }

    fn tesseract(&mut self, img: &Imagem, idioma: &str) -> Result<Vec<Palavra>> {
        let t = match &mut self.reserva {
            Some(t) => t,
            None => self
                .reserva
                .insert(Tesseract::new(self.reserva_modelo, idioma)?),
        };
        t.reconhecer(img, idioma)
    }
}

impl OcrEngine for Maximo {
    fn reconhecer(&mut self, img: &Imagem, idioma: &str) -> Result<Vec<Palavra>> {
        self.aviso = None;
        let motivo = match self.paddle.linhas(img) {
            Ok(linhas) => match confianca_da_pagina(&linhas) {
                Some(c) if c >= LIMIAR_RESERVA => return Ok(so_confiaveis(linhas)),
                Some(c) => format!("PaddleOCR com confiança baixa ({:.0}%)", c * 100.0),
                None => {
                    // página em branco para o Paddle: confere com o Tesseract
                    let palavras = self.tesseract(img, idioma)?;
                    if !palavras.is_empty() {
                        self.aviso = Some(format!(
                            "PaddleOCR não achou texto; o Tesseract achou {} palavra(s)",
                            palavras.len()
                        ));
                    }
                    return Ok(palavras);
                }
            },
            Err(e) => format!("PaddleOCR falhou ({e:#})"),
        };
        let palavras = self.tesseract(img, idioma)?;
        self.aviso = Some(format!("{motivo}; refeita com o Tesseract"));
        Ok(palavras)
    }

    fn aviso(&mut self) -> Option<String> {
        self.aviso.take()
    }
}

/// Confiança média da página, ponderada pelo tamanho de cada linha (0 a 1).
/// Página sem nenhuma linha devolve `None`.
pub fn confianca_da_pagina(linhas: &[Linha]) -> Option<f32> {
    let total: usize = linhas.iter().map(|l| l.texto.chars().count()).sum();
    (total > 0).then(|| {
        linhas
            .iter()
            .map(|l| l.confianca * l.texto.chars().count() as f32)
            .sum::<f32>()
            / total as f32
    })
}

/// As palavras das linhas com confiança suficiente.
pub fn so_confiaveis(linhas: Vec<Linha>) -> Vec<Palavra> {
    linhas
        .into_iter()
        .filter(|l| l.confianca >= REC_LIMIAR_TEXTO)
        .flat_map(|l| l.palavras)
        .collect()
}

// ---------------------------------------------------------------------------
// imagem em cinza e geometria

type Ponto = (f32, f32);
/// Cantos em sentido horário a partir do superior esquerdo: tl, tr, br, bl.
type Quad = [Ponto; 4];

fn dist(a: Ponto, b: Ponto) -> f32 {
    ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt()
}

/// Ponto do quadrilátero em coordenadas (u, v) de 0 a 1 (interpolação bilinear).
fn ponto_no_quad(q: &Quad, u: f32, v: f32) -> Ponto {
    let topo = (
        q[0].0 + (q[1].0 - q[0].0) * u,
        q[0].1 + (q[1].1 - q[0].1) * u,
    );
    let base = (
        q[3].0 + (q[2].0 - q[3].0) * u,
        q[3].1 + (q[2].1 - q[3].1) * u,
    );
    (
        topo.0 + (base.0 - topo.0) * v,
        topo.1 + (base.1 - topo.1) * v,
    )
}

struct Cinza {
    px: Vec<u8>,
    largura: usize,
    altura: usize,
}

impl Cinza {
    fn de(img: &Imagem) -> Result<Self> {
        let (w, h) = (img.largura as usize, img.altura as usize);
        let (bpp, linha) = (img.bytes_por_pixel as usize, img.bytes_por_linha as usize);
        ensure!(w > 0 && h > 0, "imagem vazia");
        ensure!(
            matches!(bpp, 1 | 3 | 4)
                && linha >= w * bpp
                && img.dados.len() >= linha * (h - 1) + w * bpp,
            "formato de imagem não suportado"
        );
        let mut px = Vec::with_capacity(w * h);
        for y in 0..h {
            let l = &img.dados[y * linha..y * linha + w * bpp];
            if bpp == 1 {
                px.extend_from_slice(l);
            } else {
                px.extend(l.chunks_exact(bpp).map(|c| {
                    ((c[0] as u32 * 299 + c[1] as u32 * 587 + c[2] as u32 * 114) / 1000) as u8
                }));
            }
        }
        Ok(Self {
            px,
            largura: w,
            altura: h,
        })
    }

    fn em(&self, x: usize, y: usize) -> f32 {
        self.px[y * self.largura + x] as f32
    }

    /// Bilinear com borda replicada.
    fn amostra(&self, x: f32, y: f32) -> f32 {
        let x = x.clamp(0.0, (self.largura - 1) as f32);
        let y = y.clamp(0.0, (self.altura - 1) as f32);
        let (x0, y0) = (x.floor() as usize, y.floor() as usize);
        let (x1, y1) = (
            (x0 + 1).min(self.largura - 1),
            (y0 + 1).min(self.altura - 1),
        );
        let (fx, fy) = (x - x0 as f32, y - y0 as f32);
        let a = self.em(x0, y0) * (1.0 - fx) + self.em(x1, y0) * fx;
        let b = self.em(x0, y1) * (1.0 - fx) + self.em(x1, y1) * fx;
        a * (1.0 - fy) + b * fy
    }

    /// Redução por média de área (ou bilinear, se for ampliar).
    fn redimensionar(&self, dw: usize, dh: usize) -> Vec<u8> {
        let (sx, sy) = (
            self.largura as f32 / dw as f32,
            self.altura as f32 / dh as f32,
        );
        let mut out = Vec::with_capacity(dw * dh);
        for y in 0..dh {
            for x in 0..dw {
                let v = if sx <= 1.0 && sy <= 1.0 {
                    self.amostra((x as f32 + 0.5) * sx - 0.5, (y as f32 + 0.5) * sy - 0.5)
                } else {
                    let (x0, x1) = (
                        (x as f32 * sx) as usize,
                        (((x + 1) as f32 * sx) as usize)
                            .max((x as f32 * sx) as usize + 1)
                            .min(self.largura),
                    );
                    let (y0, y1) = (
                        (y as f32 * sy) as usize,
                        (((y + 1) as f32 * sy) as usize)
                            .max((y as f32 * sy) as usize + 1)
                            .min(self.altura),
                    );
                    let mut s = 0u32;
                    for yy in y0..y1 {
                        for xx in x0..x1 {
                            s += self.px[yy * self.largura + xx] as u32;
                        }
                    }
                    s as f32 / ((y1 - y0) * (x1 - x0)) as f32
                };
                out.push(v.round() as u8);
            }
        }
        out
    }

    /// Recorta o quadrilátero direto para `w` x `h` (superamostragem ao reduzir).
    fn recortar(&self, q: &Quad, w: usize, h: usize) -> Vec<f32> {
        let altura_origem = dist(q[0], q[3]).max(dist(q[1], q[2]));
        let s = ((altura_origem / h as f32).ceil() as usize).clamp(1, 4);
        let passo = 1.0 / s as f32;
        let mut out = Vec::with_capacity(w * h);
        for y in 0..h {
            for x in 0..w {
                let mut soma = 0.0;
                for sy in 0..s {
                    for sx in 0..s {
                        let u = (x as f32 + (sx as f32 + 0.5) * passo) / w as f32;
                        let v = (y as f32 + (sy as f32 + 0.5) * passo) / h as f32;
                        let (px, py) = ponto_no_quad(q, u, v);
                        soma += self.amostra(px - 0.5, py - 0.5);
                    }
                }
                out.push(soma / (s * s) as f32);
            }
        }
        out
    }
}

/// Pós-processamento do DB: binariza, dilata 2x2, separa os componentes e tira o
/// retângulo de área mínima de cada um (coordenadas do mapa).
fn caixas_do_mapa(prob: &[f32], w: usize, h: usize) -> Vec<Quad> {
    let bin: Vec<bool> = prob.iter().map(|&p| p > DET_LIMIAR).collect();
    // dilatação com núcleo 2x2 (âncora do OpenCV: o pixel e os vizinhos acima/à esquerda)
    let mut mascara = vec![false; w * h];
    for y in 0..h {
        for x in 0..w {
            mascara[y * w + x] = bin[y * w + x]
                || (x > 0 && bin[y * w + x - 1])
                || (y > 0 && bin[(y - 1) * w + x])
                || (x > 0 && y > 0 && bin[(y - 1) * w + x - 1]);
        }
    }
    let mut visto = vec![false; w * h];
    let mut caixas = Vec::new();
    let mut candidatos = 0;
    let mut pilha = Vec::new();
    let mut borda: Vec<(i32, i32)> = Vec::new();
    for inicio in 0..w * h {
        if !mascara[inicio] || visto[inicio] {
            continue;
        }
        if candidatos >= DET_MAX_CANDIDATOS {
            break;
        }
        candidatos += 1;
        // componente 8-conexo; guarda só os pixels da borda (bastam para o fecho convexo)
        borda.clear();
        visto[inicio] = true;
        pilha.push(inicio);
        while let Some(i) = pilha.pop() {
            let (x, y) = ((i % w) as i32, (i / w) as i32);
            let dentro = |xx: i32, yy: i32| {
                xx >= 0
                    && yy >= 0
                    && (xx as usize) < w
                    && (yy as usize) < h
                    && mascara[yy as usize * w + xx as usize]
            };
            if !(dentro(x - 1, y) && dentro(x + 1, y) && dentro(x, y - 1) && dentro(x, y + 1)) {
                borda.push((x, y));
            }
            for (dx, dy) in [
                (-1, -1),
                (0, -1),
                (1, -1),
                (-1, 0),
                (1, 0),
                (-1, 1),
                (0, 1),
                (1, 1),
            ] {
                let (nx, ny) = (x + dx, y + dy);
                if dentro(nx, ny) {
                    let j = ny as usize * w + nx as usize;
                    if !visto[j] {
                        visto[j] = true;
                        pilha.push(j);
                    }
                }
            }
        }
        let Some(r) = retangulo_minimo(&fecho_convexo(&mut borda)) else {
            continue;
        };
        if r.lado_menor() < DET_LADO_MIN {
            continue;
        }
        if pontuacao(prob, w, h, &r) < DET_LIMIAR_CAIXA {
            continue;
        }
        // unclip: o polígono cresce area*razão/perímetro para fora
        let d = r.l * r.a * DET_UNCLIP / (2.0 * (r.l + r.a));
        let r = Retangulo {
            l: r.l + 2.0 * d,
            a: r.a + 2.0 * d,
            ..r
        };
        if r.lado_menor() < DET_LADO_MIN + 2.0 {
            continue;
        }
        caixas.push(ordenar_cantos(r.cantos()));
    }
    caixas
}

/// Média da probabilidade dentro do retângulo (o `box_score_fast`).
fn pontuacao(prob: &[f32], w: usize, h: usize, r: &Retangulo) -> f32 {
    let c = r.cantos();
    let xmin = c
        .iter()
        .map(|p| p.0)
        .fold(f32::MAX, f32::min)
        .floor()
        .clamp(0.0, (w - 1) as f32) as usize;
    let xmax = c
        .iter()
        .map(|p| p.0)
        .fold(f32::MIN, f32::max)
        .ceil()
        .clamp(0.0, (w - 1) as f32) as usize;
    let ymin = c
        .iter()
        .map(|p| p.1)
        .fold(f32::MAX, f32::min)
        .floor()
        .clamp(0.0, (h - 1) as f32) as usize;
    let ymax = c
        .iter()
        .map(|p| p.1)
        .fold(f32::MIN, f32::max)
        .ceil()
        .clamp(0.0, (h - 1) as f32) as usize;
    let (mut soma, mut n) = (0.0f64, 0usize);
    for y in ymin..=ymax {
        for x in xmin..=xmax {
            let (dx, dy) = (x as f32 - r.c.0, y as f32 - r.c.1);
            let u = dx * r.u.0 + dy * r.u.1;
            let v = -dx * r.u.1 + dy * r.u.0;
            if u.abs() <= r.l / 2.0 + 0.5 && v.abs() <= r.a / 2.0 + 0.5 {
                soma += prob[y * w + x] as f64;
                n += 1;
            }
        }
    }
    if n == 0 {
        0.0
    } else {
        (soma / n as f64) as f32
    }
}

/// Retângulo orientado: centro, eixo `u` (unitário), comprimento ao longo de `u` e
/// largura perpendicular.
#[derive(Debug, Clone, Copy)]
struct Retangulo {
    c: Ponto,
    u: Ponto,
    l: f32,
    a: f32,
}

impl Retangulo {
    fn lado_menor(&self) -> f32 {
        self.l.min(self.a)
    }

    fn cantos(&self) -> Quad {
        let (ux, uy) = (self.u.0 * self.l / 2.0, self.u.1 * self.l / 2.0);
        let (vx, vy) = (-self.u.1 * self.a / 2.0, self.u.0 * self.a / 2.0);
        let (cx, cy) = self.c;
        [
            (cx - ux - vx, cy - uy - vy),
            (cx + ux - vx, cy + uy - vy),
            (cx + ux + vx, cy + uy + vy),
            (cx - ux + vx, cy - uy + vy),
        ]
    }
}

/// Fecho convexo (cadeia monótona de Andrew), sem pontos colineares.
fn fecho_convexo(p: &mut [(i32, i32)]) -> Vec<(i32, i32)> {
    p.sort_unstable();
    if p.len() < 3 {
        return p.to_vec();
    }
    let cruz = |o: (i32, i32), a: (i32, i32), b: (i32, i32)| {
        (a.0 - o.0) as i64 * (b.1 - o.1) as i64 - (a.1 - o.1) as i64 * (b.0 - o.0) as i64
    };
    let mut h: Vec<(i32, i32)> = Vec::with_capacity(2 * p.len());
    for &q in p.iter() {
        while h.len() >= 2 && cruz(h[h.len() - 2], h[h.len() - 1], q) <= 0 {
            h.pop();
        }
        h.push(q);
    }
    let inferior = h.len() + 1;
    for &q in p.iter().rev().skip(1) {
        while h.len() >= inferior && cruz(h[h.len() - 2], h[h.len() - 1], q) <= 0 {
            h.pop();
        }
        h.push(q);
    }
    h.pop();
    h
}

/// Retângulo de área mínima que contém o polígono convexo (pinças rotativas:
/// um dos lados coincide com uma aresta do fecho).
fn retangulo_minimo(fecho: &[(i32, i32)]) -> Option<Retangulo> {
    let pts: Vec<Ponto> = fecho.iter().map(|&(x, y)| (x as f32, y as f32)).collect();
    match pts.len() {
        0 => return None,
        1 => {
            return Some(Retangulo {
                c: pts[0],
                u: (1.0, 0.0),
                l: 0.0,
                a: 0.0,
            });
        }
        _ => {}
    }
    let mut melhor: Option<(f32, Retangulo)> = None;
    for i in 0..pts.len() {
        let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
        let n = dist(a, b);
        if n == 0.0 {
            continue;
        }
        let u = ((b.0 - a.0) / n, (b.1 - a.1) / n);
        let (mut umin, mut umax, mut vmin, mut vmax) = (f32::MAX, f32::MIN, f32::MAX, f32::MIN);
        for p in &pts {
            let pu = p.0 * u.0 + p.1 * u.1;
            let pv = -p.0 * u.1 + p.1 * u.0;
            umin = umin.min(pu);
            umax = umax.max(pu);
            vmin = vmin.min(pv);
            vmax = vmax.max(pv);
        }
        let area = (umax - umin) * (vmax - vmin);
        if melhor.is_none_or(|m| area < m.0) {
            let (cu, cv) = ((umin + umax) / 2.0, (vmin + vmax) / 2.0);
            let c = (cu * u.0 - cv * u.1, cu * u.1 + cv * u.0);
            melhor = Some((
                area,
                Retangulo {
                    c,
                    u,
                    l: umax - umin,
                    a: vmax - vmin,
                },
            ));
        }
    }
    melhor.map(|m| m.1)
}

/// tl, tr, br, bl (o `order_points_clockwise` do RapidOCR).
fn ordenar_cantos(mut c: Quad) -> Quad {
    c.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (mut esq, mut dir) = ([c[0], c[1]], [c[2], c[3]]);
    esq.sort_by(|a, b| a.1.total_cmp(&b.1));
    dir.sort_by(|a, b| a.1.total_cmp(&b.1));
    [esq[0], dir[0], dir[1], esq[1]]
}

/// De cima para baixo; caixas com o topo a menos de 10 px (no mapa da detecção)
/// contam como a mesma linha e vão da esquerda para a direita.
fn ordenar_caixas(caixas: &mut [Quad], escala_y: f32) {
    caixas.sort_by(|a, b| a[0].1.total_cmp(&b[0].1));
    let limiar = 10.0 * escala_y;
    let mut linha = 0usize;
    let mut ids = Vec::with_capacity(caixas.len());
    for i in 0..caixas.len() {
        if i > 0 && caixas[i][0].1 - caixas[i - 1][0].1 >= limiar {
            linha += 1;
        }
        ids.push(linha);
    }
    let mut com_id: Vec<(usize, Quad)> = ids.into_iter().zip(caixas.iter().copied()).collect();
    com_id.sort_by(|a, b| a.0.cmp(&b.0).then(a.1[0].0.total_cmp(&b.1[0].0)));
    for (dst, (_, q)) in caixas.iter_mut().zip(com_id) {
        *dst = q;
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn retangulo_minimo_de_um_retangulo_girado() {
        // retângulo 40x10 girado 30°
        let (c, s) = (30f32.to_radians().cos(), 30f32.to_radians().sin());
        let mut pts = Vec::new();
        for i in -20..=20 {
            for j in -5..=5 {
                let (x, y) = (i as f32, j as f32);
                pts.push((
                    (100.0 + x * c - y * s).round() as i32,
                    (100.0 + x * s + y * c).round() as i32,
                ));
            }
        }
        let r = retangulo_minimo(&fecho_convexo(&mut pts)).unwrap();
        let (l, a) = (r.l.max(r.a), r.l.min(r.a));
        assert!(
            (l - 40.0).abs() < 2.0 && (a - 10.0).abs() < 2.0,
            "{l} x {a}"
        );
        assert!((r.c.0 - 100.0).abs() < 1.0 && (r.c.1 - 100.0).abs() < 1.0);
    }

    #[test]
    fn mapa_com_duas_linhas_da_duas_caixas_em_ordem() {
        let (w, h) = (200, 60);
        let mut prob = vec![0f32; w * h];
        for (y0, x0) in [(40, 20), (10, 30)] {
            for y in y0..y0 + 8 {
                for x in x0..x0 + 150 {
                    prob[y * w + x] = 0.9;
                }
            }
        }
        let mut caixas = caixas_do_mapa(&prob, w, h);
        ordenar_caixas(&mut caixas, 1.0);
        assert_eq!(caixas.len(), 2);
        // a de cima primeiro; o unclip alarga a caixa para além dos 150x8
        assert!(caixas[0][0].1 < caixas[1][0].1);
        let largura = dist(caixas[0][0], caixas[0][1]);
        assert!(largura > 152.0 && largura < 175.0, "{largura}");
    }
}
