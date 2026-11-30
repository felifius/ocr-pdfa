//! Teste de ponta a ponta da camada de texto: gera PDFs só com imagem (com e sem
//! /Rotate, MediaBox deslocada e CropBox), roda o pipeline e confere, pelo próprio
//! pdfium, que o texto invisível cai em cima das letras desenhadas.
//!
//! Precisa do pdfium: defina PDFIUM_DIR com a pasta do pdfium.dll / libpdfium.so.
//! Sem a variável o teste é pulado (com aviso). Com VERAPDF definido, as saídas
//! (PDF/A-2b) também passam pelo veraPDF.

use std::path::PathBuf;

use lopdf::{Dictionary, Document, Object, Stream};
use ocr_pdfa_core::ocr::tesseract::Tesseract;
use ocr_pdfa_core::pipeline::{Opcoes, processar_arquivo};
use ocr_pdfa_core::textlayer::Geometria;
use ocr_pdfa_core::{MODELO_BEST, render};
use pdfium_render::prelude::*;

const DPI_IMAGEM: f32 = 200.0;
const DPI_CONFERENCIA: f32 = 100.0;

/// PDF de uma página com texto vetorial (Helvetica), usado só para gerar a imagem.
fn pdf_texto() -> Vec<u8> {
    let mut doc = Document::with_version("1.7");
    let pages = doc.new_object_id();
    let fonte = doc.add_object(Dictionary::from_iter([
        ("Type", Object::Name(b"Font".to_vec())),
        ("Subtype", Object::Name(b"Type1".to_vec())),
        ("BaseFont", Object::Name(b"Helvetica".to_vec())),
    ]));
    let conteudo = b"BT /F1 28 Tf 60 300 Td (Contrato de prestacao de servicos) Tj 0 -60 Td (Pagamento mensal em dinheiro) Tj ET".to_vec();
    let conteudo = doc.add_object(Stream::new(Dictionary::new(), conteudo));
    let pagina = doc.add_object(Dictionary::from_iter([
        ("Type", Object::Name(b"Page".to_vec())),
        ("Parent", Object::Reference(pages)),
        (
            "MediaBox",
            Object::Array(vec![0.into(), 0.into(), 600.into(), 400.into()]),
        ),
        ("Contents", Object::Reference(conteudo)),
        (
            "Resources",
            Object::Dictionary(Dictionary::from_iter([(
                "Font",
                Object::Dictionary(Dictionary::from_iter([("F1", Object::Reference(fonte))])),
            )])),
        ),
    ]));
    fechar(doc, pages, pagina)
}

fn fechar(mut doc: Document, pages: lopdf::ObjectId, pagina: lopdf::ObjectId) -> Vec<u8> {
    doc.objects.insert(
        pages,
        Object::Dictionary(Dictionary::from_iter([
            ("Type", Object::Name(b"Pages".to_vec())),
            ("Kids", Object::Array(vec![Object::Reference(pagina)])),
            ("Count", Object::Integer(1)),
        ])),
    );
    let catalogo = doc.add_object(Dictionary::from_iter([
        ("Type", Object::Name(b"Catalog".to_vec())),
        ("Pages", Object::Reference(pages)),
    ]));
    doc.trailer.set("Root", Object::Reference(catalogo));
    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    out
}

/// PDF "escaneado" como um scanner grava: a imagem fica desenhada girada no conteúdo
/// e o /Rotate a endireita, então na tela a página aparece em pé.
fn pdf_imagem(
    img: &ocr_pdfa_core::ocr::Imagem,
    x0: f32,
    y0: f32,
    rotate: i64,
    crop: Option<[f32; 4]>,
) -> Vec<u8> {
    let (w, h) = (
        img.largura as f32 * 72.0 / DPI_IMAGEM,
        img.altura as f32 * 72.0 / DPI_IMAGEM,
    );
    let rot = rotate.rem_euclid(360) as u16;
    let (bw, bh) = if rot.is_multiple_of(180) {
        (w, h)
    } else {
        (h, w)
    };
    let geo = Geometria {
        caixa: [x0, y0, x0 + bw, y0 + bh],
        rotacao: rot,
    };
    let [a, b, c, d, e, f] = geo.matriz_exibido_para_usuario();
    let mut doc = Document::with_version("1.7");
    let pages = doc.new_object_id();
    let mut imagem = Stream::new(
        Dictionary::from_iter([
            ("Type", Object::Name(b"XObject".to_vec())),
            ("Subtype", Object::Name(b"Image".to_vec())),
            ("Width", Object::Integer(img.largura as i64)),
            ("Height", Object::Integer(img.altura as i64)),
            ("ColorSpace", Object::Name(b"DeviceGray".to_vec())),
            ("BitsPerComponent", Object::Integer(8)),
        ]),
        img.dados.clone(),
    );
    imagem.compress().unwrap();
    let imagem = doc.add_object(imagem);
    // imagem ocupa a página exibida inteira: quadrado unitário -> [0,w]x[0,h] exibido -> usuário
    let conteudo =
        format!("q {a} {b} {c} {d} {e} {f} cm {w} 0 0 {h} 0 0 cm /Im0 Do Q").into_bytes();
    let conteudo = doc.add_object(Stream::new(Dictionary::new(), conteudo));
    let mut pagina = Dictionary::from_iter([
        ("Type", Object::Name(b"Page".to_vec())),
        ("Parent", Object::Reference(pages)),
        (
            "MediaBox",
            Object::Array(vec![
                Object::Real(x0),
                Object::Real(y0),
                Object::Real(x0 + bw),
                Object::Real(y0 + bh),
            ]),
        ),
        ("Rotate", Object::Integer(rotate)),
        ("Contents", Object::Reference(conteudo)),
        (
            "Resources",
            Object::Dictionary(Dictionary::from_iter([(
                "XObject",
                Object::Dictionary(Dictionary::from_iter([("Im0", Object::Reference(imagem))])),
            )])),
        ),
    ]);
    if let Some(c) = crop {
        pagina.set(
            "CropBox",
            Object::Array(c.iter().map(|v| Object::Real(*v)).collect()),
        );
    }
    let pagina = doc.add_object(pagina);
    fechar(doc, pages, pagina)
}

/// Caixa (em pixels do bitmap renderizado) que envolve os pixels escuros.
fn caixa_escura(img: &ocr_pdfa_core::ocr::Imagem) -> [f32; 4] {
    let (mut l, mut t, mut r, mut b) = (u32::MAX, u32::MAX, 0, 0);
    for y in 0..img.altura {
        for x in 0..img.largura {
            if img.dados[(y * img.bytes_por_linha + x) as usize] < 128 {
                (l, t, r, b) = (l.min(x), t.min(y), r.max(x), b.max(y));
            }
        }
    }
    [l as f32, t as f32, r as f32, b as f32]
}

/// Caixa (em pixels, mesma renderização) que envolve os caracteres visíveis do texto
/// (ignora os espaços que a camada põe depois de cada palavra).
fn caixa_texto(pagina: &PdfPage, config: &PdfRenderConfig) -> [f32; 4] {
    let texto = pagina.text().unwrap();
    let mut c = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    for ch in texto.chars().iter() {
        if ch.unicode_char().is_none_or(char::is_whitespace) {
            continue;
        }
        let r = ch.loose_bounds().unwrap();
        for (x, y) in [(r.left(), r.bottom()), (r.right(), r.top())] {
            let (px, py) = pagina.points_to_pixels(x, y, config).unwrap();
            c = [
                c[0].min(px as f32),
                c[1].min(py as f32),
                c[2].max(px as f32),
                c[3].max(py as f32),
            ];
        }
    }
    c
}

#[test]
fn texto_invisivel_cai_sobre_as_letras_em_todas_as_geometrias() {
    let Some(pasta) = std::env::var_os("PDFIUM_DIR") else {
        eprintln!("PDFIUM_DIR não definido: teste pulado");
        return;
    };
    let pdfium = render::carregar_pdfium(&PathBuf::from(pasta)).unwrap();
    let mut motor = Tesseract::new(MODELO_BEST, "por").unwrap();
    let dir = std::env::temp_dir().join(format!("ocrpdfa-camada-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();

    let fonte_bytes = pdf_texto();
    let fonte_doc = pdfium.load_pdf_from_byte_slice(&fonte_bytes, None).unwrap();
    let img =
        render::renderizar_cinza(&fonte_doc.pages().get(0).unwrap(), DPI_IMAGEM as u32).unwrap();

    // página exibida de 600x400 pt; CropBox corta 20 pt de cada lado (as letras ficam dentro)
    #[allow(clippy::type_complexity)]
    let casos: [(&str, f32, f32, i64, Option<[f32; 4]>); 5] = [
        ("sem rotação", 0.0, 0.0, 0, None),
        ("rotate 90", 0.0, 0.0, 90, None),
        (
            "rotate 180 + CropBox",
            0.0,
            0.0,
            180,
            Some([20.0, 20.0, 580.0, 380.0]),
        ),
        ("rotate 270 + MediaBox deslocada", 50.0, 30.0, 270, None),
        (
            "rotate -90 + deslocada + CropBox",
            50.0,
            30.0,
            -90,
            Some([70.0, 50.0, 430.0, 610.0]),
        ),
    ];
    let opcoes = Opcoes {
        dpi: 300,
        idioma: "por".into(),
        forcar_ocr: false,
        pdfa: true,
    };
    let config = PdfRenderConfig::new()
        .scale_page_by_factor(DPI_CONFERENCIA / 72.0)
        .set_format(PdfBitmapFormat::BGRx);

    for (nome, x0, y0, rot, crop) in casos {
        let entrada = dir.join("entrada.pdf");
        let saida = dir.join("saida.pdf");
        std::fs::write(&entrada, pdf_imagem(&img, x0, y0, rot, crop)).unwrap();
        let resumo =
            processar_arquivo(&pdfium, &mut motor, &entrada, &saida, &opcoes, |_, _| {}).unwrap();
        assert_eq!(
            (resumo.com_ocr, resumo.erros.len()),
            (1, 0),
            "{nome}: {resumo:?}"
        );

        let doc = pdfium.load_pdf_from_file(&saida, None).unwrap();
        let pagina = doc.pages().get(0).unwrap();
        let texto = render::texto_completo(&pagina).unwrap();
        for palavra in ["Contrato", "prestacao", "Pagamento", "dinheiro"] {
            assert!(
                texto.contains(palavra),
                "{nome}: '{palavra}' não está em {texto:?}"
            );
        }

        let escura =
            caixa_escura(&render::renderizar_cinza(&pagina, DPI_CONFERENCIA as u32).unwrap());
        let txt = caixa_texto(&pagina, &config);
        let tolerancia = 6.0; // px a 100 dpi ≈ 1,5 mm
        for i in 0..4 {
            assert!(
                (escura[i] - txt[i]).abs() <= tolerancia,
                "{nome}: texto {txt:?} longe das letras {escura:?}"
            );
        }

        // PDF/A-2b validado pelo veraPDF, se disponível (VERAPDF = comando que recebe o
        // arquivo e imprime "PASS ..." / "FAIL ...", ex.: o verapdf --format text -f 2b).
        if let Some(cmd) = std::env::var_os("VERAPDF") {
            let out = std::process::Command::new(&cmd)
                .arg(&saida)
                .output()
                .unwrap();
            let txt = String::from_utf8_lossy(&out.stdout);
            assert!(
                txt.trim_start().starts_with("PASS"),
                "{nome}: veraPDF reprovou:\n{txt}"
            );
        }

        // Rodar de novo na saída: a página agora tem texto e deve ser pulada,
        // e o arquivo sai idêntico (nada é reescrito).
        let saida2 = dir.join("saida2.pdf");
        let resumo2 =
            processar_arquivo(&pdfium, &mut motor, &saida, &saida2, &opcoes, |_, _| {}).unwrap();
        assert_eq!(
            (resumo2.com_texto, resumo2.com_ocr),
            (1, 0),
            "{nome}: {resumo2:?}"
        );
        assert_eq!(
            std::fs::read(&saida).unwrap(),
            std::fs::read(&saida2).unwrap(),
            "{nome}"
        );
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

/// PaddleOCR (modo Máximo) na mesma imagem: lê as duas frases e as caixas das
/// palavras ficam sobre as letras. Precisa de ORT_DIR (pasta do onnxruntime.dll /
/// libonnxruntime.so) e PDFIUM_DIR; sem elas o teste é pulado.
#[test]
fn paddle_le_e_posiciona_as_palavras() {
    let (Some(pdfium_dir), Some(ort_dir)) =
        (std::env::var_os("PDFIUM_DIR"), std::env::var_os("ORT_DIR"))
    else {
        eprintln!("AVISO: PDFIUM_DIR/ORT_DIR não definidos; teste do PaddleOCR pulado");
        return;
    };
    let pdfium = render::carregar_pdfium(&PathBuf::from(pdfium_dir)).unwrap();
    let fonte_bytes = pdf_texto();
    let fonte_doc = pdfium.load_pdf_from_byte_slice(&fonte_bytes, None).unwrap();
    let img =
        render::renderizar_cinza(&fonte_doc.pages().get(0).unwrap(), DPI_IMAGEM as u32).unwrap();
    let mut motor = ocr_pdfa_core::ocr::paddle::Paddle::new(
        &PathBuf::from(ort_dir),
        ocr_pdfa_core::MODELO_PADDLE_DET,
        ocr_pdfa_core::MODELO_PADDLE_REC,
    )
    .unwrap();
    let palavras = ocr_pdfa_core::ocr::OcrEngine::reconhecer(&mut motor, &img, "por").unwrap();
    let texto: Vec<&str> = palavras.iter().map(|p| p.texto.as_str()).collect();
    assert_eq!(
        texto.join(" "),
        "Contrato de prestacao de servicos Pagamento mensal em dinheiro"
    );
    let escura = caixa_escura(&img);
    for p in &palavras {
        let [l, t, r, b] = p.bbox;
        assert!(r > l && b > t && p.confianca > 80.0, "{p:?}");
        // dentro da área das letras, com folga do "unclip"
        assert!(
            l >= escura[0] - 15.0
                && r <= escura[2] + 15.0
                && t >= escura[1] - 15.0
                && b <= escura[3] + 15.0,
            "{p:?} fora de {escura:?}"
        );
    }
    // "Contrato" começa onde começam as letras
    assert!(
        (palavras[0].bbox[0] - escura[0]).abs() < 12.0,
        "{:?} x {escura:?}",
        palavras[0]
    );
}
