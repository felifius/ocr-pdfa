use std::path::PathBuf;              // tipo que representa um caminho de arquivo
use std::process::ExitCode;          // código de saída do programa (0 = ok, 1 = erro)
use std::time::Instant;              // relógio para medir quanto tempo cada etapa levou

use anyhow::{Context, Result};       // Result = "deu certo ou deu erro"; Context = anexa uma mensagem ao erro
use ocr_pdfa_core::ocr::OcrEngine;   // a "interface" comum dos motores de OCR (Tesseract, Paddle no futuro)
use ocr_pdfa_core::ocr::tesseract::{self, Tesseract}; // o motor Tesseract do nosso crate core
use ocr_pdfa_core::{MODELO_POR, render};              // o modelo por.traineddata embutido e as funções do pdfium

const DPI_PADRAO: u32 = 300;         // resolução usada se o usuário não informar outra (igual ao modo Normal)

fn main() -> ExitCode {              // ponto de entrada do programa
    match executar() {               // roda tudo e olha o resultado
        Ok(()) => ExitCode::SUCCESS, // deu certo → sai com código 0
        Err(e) => {                  // deu erro →
            eprintln!("ERRO: {e:#}");// imprime o erro completo (com a cadeia de causas) no stderr
            ExitCode::FAILURE        // e sai com código 1
        }
    }
}

fn executar() -> Result<()> {
    // Limita o OpenMP do Tesseract a 1 thread. Quem paraleliza somos nós, entre páginas.
    // (O Tesseract do vcpkg já vem sem OpenMP; isto é só uma garantia.)
    unsafe { std::env::set_var("OMP_THREAD_LIMIT", "1") }; // "unsafe" porque mexer em variável de ambiente
                                                           // só é seguro antes de existirem outras threads

    let mut args = std::env::args_os().skip(1);   // argumentos da linha de comando, pulando o nome do exe
    let pdf = PathBuf::from(                      // o 1º argumento é o caminho do PDF
        args.next()
            .context("uso: ocr-pdfa-cli <arquivo.pdf> [dpi]")?, // se faltar, erro com a forma de uso
    );
    let dpi = match args.next() {                 // o 2º argumento (opcional) é o dpi
        Some(v) => v.to_string_lossy().parse().context("dpi inválido")?, // converte texto → número
        None => DPI_PADRAO,                       // não informado → 300
    };

    let pasta_exe = std::env::current_exe()?      // caminho completo do próprio .exe
        .parent()                                 // a pasta onde ele está
        .context("pasta do executável")?
        .to_path_buf();
    let pdfium = render::carregar_pdfium(&pasta_exe)?; // carrega o pdfium.dll que fica ao lado do exe
    let doc = pdfium
        .load_pdf_from_file(&pdf, None)           // abre o PDF (None = sem senha)
        .with_context(|| format!("abrindo {}", pdf.display()))?; // se falhar, diz qual arquivo

    let Some((indice, pagina)) = doc              // procura a primeira página SEM texto:
        .pages()                                  //   todas as páginas do documento
        .iter()                                   //   percorre uma a uma
        .enumerate()                              //   junto com o número (0, 1, 2…)
        .find(|(_, p)| !render::pagina_tem_texto(p).unwrap_or(false)) // para na primeira sem texto
    else {                                        // se todas já têm texto:
        println!(
            "Todas as {} páginas já têm texto. Nada a fazer.",
            doc.pages().len()
        );
        return Ok(());                            // termina sem erro
    };

    let t0 = Instant::now();                      // começa a cronometrar
    let mut motor = Tesseract::new(MODELO_POR, "por")?; // cria o Tesseract e carrega o modelo DA MEMÓRIA
    let t_init = t0.elapsed();                    // tempo para carregar o modelo

    let t0 = Instant::now();
    let img = render::renderizar_cinza(&pagina, dpi)?; // desenha a página como imagem cinza, em memória
    let t_render = t0.elapsed();                  // tempo de renderização

    let t0 = Instant::now();
    let palavras = motor.reconhecer(&img, "por")?;// roda o OCR e recebe a lista de palavras
    let t_ocr = t0.elapsed();                     // tempo do OCR

    println!(                                     // linha de resumo
        "Tesseract {} | página {} | {}x{} px @ {} dpi | {} palavras",
        tesseract::versao(),                      // versão do Tesseract que foi linkado
        indice + 1,                               // número da página (humano, começa em 1)
        img.largura,
        img.altura,
        dpi,
        palavras.len()
    );
    println!(                                     // linha com os tempos, em milissegundos
        "tempos: carregar modelo {:.0} ms, renderizar {:.0} ms, OCR {:.0} ms",
        t_init.as_secs_f64() * 1e3,
        t_render.as_secs_f64() * 1e3,
        t_ocr.as_secs_f64() * 1e3
    );
    for p in &palavras {                          // para cada palavra reconhecida:
        let [l, t, r, b] = p.bbox;                //   caixa: esquerda, topo, direita, base (em pixels)
        println!(
            "{:5.1}  [{l:.0},{t:.0},{r:.0},{b:.0}]  {}", // imprime confiança, caixa e o texto
            p.confianca, p.texto
        );
    }
    Ok(())                                        // fim, sem erro
}
