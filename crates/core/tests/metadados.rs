//! Metadados antes e depois: o OCR, o PDF/A e a remoção do PDF/A não podem mexer
//! nos metadados do arquivo nem na estrutura do documento. Confere o /Info (com
//! acentos e chave própria), o XMP (com namespace próprio), idioma, marcadores,
//! rótulos de página, anexos, preferências de exibição, anotações, /Rotate,
//! MediaBox e a imagem escaneada (byte a byte).
//!
//! Somente PDF/A e Remover PDF/A rodam sempre. O OCR precisa do pdfium
//! (PDFIUM_DIR); sem a variável essa parte é pulada (com aviso).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use lopdf::{Dictionary, Document, Object, ObjectId, Stream, StringFormat};
use ocr_pdfa_core::ocr::tesseract::Tesseract;
use ocr_pdfa_core::pipeline::{self, Opcoes};
use ocr_pdfa_core::{MODELO_FAST, render};

const NS_EMPRESA: &str = "http://exemplo.com.br/ns/empresa/1.0/";

fn texto(s: &str) -> Object {
    // UTF-16BE com BOM, como os geradores gravam texto com acento
    let mut b = vec![0xFE, 0xFF];
    for u in s.encode_utf16() {
        b.extend(u.to_be_bytes());
    }
    Object::String(b, StringFormat::Hexadecimal)
}

fn nome(n: &str) -> Object {
    Object::Name(n.as_bytes().to_vec())
}

fn xmp(pdfa: bool) -> String {
    let marca = if pdfa {
        "<pdfaid:part>2</pdfaid:part><pdfaid:conformance>B</pdfaid:conformance>"
    } else {
        ""
    };
    format!(
        "<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n\
<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n\
<rdf:Description rdf:about=\"\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\" \
xmlns:xmpMM=\"http://ns.adobe.com/xap/1.0/mm/\" xmlns:pdfaid=\"http://www.aiim.org/pdfa/ns/id/\" \
xmlns:empresa=\"{NS_EMPRESA}\">\n\
<dc:title><rdf:Alt><rdf:li xml:lang=\"x-default\">Contrato de prestação — São Paulo</rdf:li></rdf:Alt></dc:title>\n\
<xmpMM:DocumentID>uuid:11111111-2222-3333-4444-555555555555</xmpMM:DocumentID>\n\
{marca}<empresa:Setor>Jurídico</empresa:Setor>\n\
</rdf:Description></rdf:RDF></x:xmpmeta>\n<?xpacket end=\"w\"?>"
    )
}

/// Duas páginas: a 1ª com texto digital e um link; a 2ª "escaneada" (só imagem,
/// /Rotate 90, MediaBox deslocada). Metadados em tudo que dá.
fn pdf_de_teste(pdfa: bool) -> Vec<u8> {
    let mut doc = Document::with_version("1.7");
    let pages = doc.new_object_id();

    let fonte = doc.add_object(Dictionary::from_iter([
        ("Type", nome("Font")),
        ("Subtype", nome("Type1")),
        ("BaseFont", nome("Helvetica")),
    ]));
    let c1 = doc.add_object(Stream::new(
        Dictionary::new(),
        b"BT /F1 14 Tf 72 750 Td (Indice do contrato) Tj ET".to_vec(),
    ));
    let link = doc.add_object(Dictionary::from_iter([
        ("Type", nome("Annot")),
        ("Subtype", nome("Link")),
        (
            "Rect",
            Object::Array(vec![72.into(), 740.into(), 300.into(), 765.into()]),
        ),
        (
            "A",
            Object::Dictionary(Dictionary::from_iter([
                ("S", nome("URI")),
                (
                    "URI",
                    Object::string_literal("https://exemplo.com.br/contrato"),
                ),
            ])),
        ),
    ]));
    let p1 = doc.add_object(Dictionary::from_iter([
        ("Type", nome("Page")),
        ("Parent", Object::Reference(pages)),
        (
            "MediaBox",
            Object::Array(vec![0.into(), 0.into(), 595.into(), 842.into()]),
        ),
        ("Contents", Object::Reference(c1)),
        ("Annots", Object::Array(vec![Object::Reference(link)])),
        (
            "Resources",
            Object::Dictionary(Dictionary::from_iter([(
                "Font",
                Object::Dictionary(Dictionary::from_iter([("F1", Object::Reference(fonte))])),
            )])),
        ),
    ]));

    // imagem cinza 64x48 com uma faixa escura: o OCR roda, mesmo sem achar palavra
    let (w, h) = (64u32, 48u32);
    let pixels: Vec<u8> = (0..w * h)
        .map(|i| if (i / w) % 12 < 3 { 30 } else { 240 })
        .collect();
    let imagem = doc.add_object(Stream::new(
        Dictionary::from_iter([
            ("Type", nome("XObject")),
            ("Subtype", nome("Image")),
            ("Width", (w as i64).into()),
            ("Height", (h as i64).into()),
            ("ColorSpace", nome("DeviceGray")),
            ("BitsPerComponent", 8.into()),
        ]),
        pixels,
    ));
    let c2 = doc.add_object(Stream::new(
        Dictionary::new(),
        b"q 400 0 0 300 50 30 cm /Im0 Do Q".to_vec(),
    ));
    let p2 = doc.add_object(Dictionary::from_iter([
        ("Type", nome("Page")),
        ("Parent", Object::Reference(pages)),
        (
            "MediaBox",
            Object::Array(vec![50.into(), 30.into(), 450.into(), 330.into()]),
        ),
        ("Rotate", 90.into()),
        ("Contents", Object::Reference(c2)),
        (
            "Resources",
            Object::Dictionary(Dictionary::from_iter([(
                "XObject",
                Object::Dictionary(Dictionary::from_iter([("Im0", Object::Reference(imagem))])),
            )])),
        ),
    ]));
    doc.objects.insert(
        pages,
        Object::Dictionary(Dictionary::from_iter([
            ("Type", nome("Pages")),
            (
                "Kids",
                Object::Array(vec![Object::Reference(p1), Object::Reference(p2)]),
            ),
            ("Count", 2.into()),
        ])),
    );

    // marcadores: "Capítulo 1" -> pág. 1, "Capítulo 2" -> pág. 2
    let outlines = doc.new_object_id();
    let m1 = doc.new_object_id();
    let m2 = doc.new_object_id();
    let destino = |p: ObjectId| Object::Array(vec![Object::Reference(p), nome("Fit")]);
    doc.objects.insert(
        m1,
        Object::Dictionary(Dictionary::from_iter([
            ("Title", texto("Capítulo 1 — Índice")),
            ("Parent", Object::Reference(outlines)),
            ("Next", Object::Reference(m2)),
            ("Dest", destino(p1)),
        ])),
    );
    doc.objects.insert(
        m2,
        Object::Dictionary(Dictionary::from_iter([
            ("Title", texto("Capítulo 2 — Cláusulas")),
            ("Parent", Object::Reference(outlines)),
            ("Prev", Object::Reference(m1)),
            ("Dest", destino(p2)),
        ])),
    );
    doc.objects.insert(
        outlines,
        Object::Dictionary(Dictionary::from_iter([
            ("Type", nome("Outlines")),
            ("First", Object::Reference(m1)),
            ("Last", Object::Reference(m2)),
            ("Count", 2.into()),
        ])),
    );

    let anexo = doc.add_object(Stream::new(
        Dictionary::from_iter([("Type", nome("EmbeddedFile"))]),
        "conteúdo do anexo".as_bytes().to_vec(),
    ));
    let espec = doc.add_object(Dictionary::from_iter([
        ("Type", nome("Filespec")),
        ("F", Object::string_literal("anexo.txt")),
        ("UF", texto("anexo.txt")),
        (
            "EF",
            Object::Dictionary(Dictionary::from_iter([("F", Object::Reference(anexo))])),
        ),
    ]));
    let meta = doc.add_object(Stream::new(
        Dictionary::from_iter([("Type", nome("Metadata")), ("Subtype", nome("XML"))]),
        xmp(pdfa).into_bytes(),
    ));
    let catalogo = doc.add_object(Dictionary::from_iter([
        ("Type", nome("Catalog")),
        ("Pages", Object::Reference(pages)),
        ("Metadata", Object::Reference(meta)),
        ("Lang", texto("pt-BR")),
        ("PageMode", nome("UseOutlines")),
        ("Outlines", Object::Reference(outlines)),
        (
            "ViewerPreferences",
            Object::Dictionary(Dictionary::from_iter([(
                "DisplayDocTitle",
                Object::Boolean(true),
            )])),
        ),
        (
            "PageLabels",
            Object::Dictionary(Dictionary::from_iter([(
                "Nums",
                Object::Array(vec![
                    0.into(),
                    Object::Dictionary(Dictionary::from_iter([("S", nome("r"))])),
                    1.into(),
                    Object::Dictionary(Dictionary::from_iter([
                        ("S", nome("D")),
                        ("P", Object::string_literal("A-")),
                    ])),
                ]),
            )])),
        ),
        (
            "Names",
            Object::Dictionary(Dictionary::from_iter([(
                "EmbeddedFiles",
                Object::Dictionary(Dictionary::from_iter([(
                    "Names",
                    Object::Array(vec![
                        Object::string_literal("anexo.txt"),
                        Object::Reference(espec),
                    ]),
                )])),
            )])),
        ),
    ]));
    let info = doc.add_object(Dictionary::from_iter([
        ("Title", texto("Contrato de prestação — São Paulo")),
        ("Author", texto("José Ângelo Conceição")),
        ("Subject", texto("Teste de metadados (ç ã é)")),
        ("Keywords", Object::string_literal("contrato; OCR; PDF/A")),
        ("Creator", Object::string_literal("Gerador de teste 1.0")),
        ("Producer", Object::string_literal("Scanner XYZ")),
        (
            "CreationDate",
            Object::string_literal("D:20230415093012-03'00'"),
        ),
        ("ModDate", Object::string_literal("D:20240102101500-03'00'")),
        (
            "NumeroProcesso",
            Object::string_literal("0001234-56.2024.8.26.0100"),
        ),
    ]));
    doc.trailer.set("Root", Object::Reference(catalogo));
    doc.trailer.set("Info", Object::Reference(info));
    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    out
}

/// Forma comparável de um objeto: segue referências, troca página por "pág N" e
/// não volta pelos ponteiros /Parent e /Prev (evita ciclo).
fn canon(doc: &Document, paginas: &HashMap<ObjectId, u32>, o: &Object, nivel: u32) -> String {
    if nivel > 12 {
        return "…".into();
    }
    match o {
        Object::Reference(id) => match paginas.get(id) {
            Some(n) => format!("pág {n}"),
            None => match doc.get_object(*id) {
                Ok(alvo) => canon(doc, paginas, alvo, nivel + 1),
                Err(_) => "ref quebrada".into(),
            },
        },
        Object::Dictionary(d) => canon_dic(doc, paginas, d, nivel),
        Object::Stream(s) => {
            let dados = s
                .decompressed_content()
                .unwrap_or_else(|_| s.content.clone());
            let mut d = s.dict.clone();
            for k in ["Length", "Filter", "DecodeParms"] {
                d.remove(k.as_bytes());
            }
            format!(
                "stream{} {:?}",
                canon_dic(doc, paginas, &d, nivel),
                String::from_utf8_lossy(&dados)
            )
        }
        Object::Array(a) => format!(
            "[{}]",
            a.iter()
                .map(|x| canon(doc, paginas, x, nivel + 1))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Object::String(..) => format!("{:?}", lopdf::decode_text_string(o).unwrap_or_default()),
        Object::Integer(i) => i.to_string(),
        Object::Real(r) => format!("{r}"),
        outro => format!("{outro:?}"),
    }
}

fn canon_dic(
    doc: &Document,
    paginas: &HashMap<ObjectId, u32>,
    d: &Dictionary,
    nivel: u32,
) -> String {
    // /F das anotações: o PDF/A liga "imprimir" de propósito (conferido à parte)
    let anotacao = d.get(b"Type").and_then(Object::as_name).ok() == Some(b"Annot".as_slice());
    let mut itens: Vec<String> = d
        .iter()
        .filter(|(k, _)| !matches!(k.as_slice(), b"Parent" | b"Prev"))
        .filter(|(k, _)| !(anotacao && k.as_slice() == b"F"))
        .map(|(k, v)| {
            format!(
                "{}: {}",
                String::from_utf8_lossy(k),
                canon(doc, paginas, v, nivel + 1)
            )
        })
        .collect();
    itens.sort();
    format!("{{{}}}", itens.join(", "))
}

fn ler_xmp(doc: &Document) -> String {
    let id = doc
        .catalog()
        .unwrap()
        .get(b"Metadata")
        .unwrap()
        .as_reference()
        .unwrap();
    let s = doc.get_object(id).unwrap().as_stream().unwrap();
    let b = s
        .decompressed_content()
        .unwrap_or_else(|_| s.content.clone());
    String::from_utf8(b).unwrap()
}

/// XMP sem os campos pdfaid e sem o bloco de descrição PDF/A dos campos próprios
/// (os únicos acréscimos permitidos), e sem espaços entre tags.
fn xmp_sem_pdfaid(x: &str) -> String {
    let mut s = x.to_owned();
    if let Some(i) = s.find("<!-- ocr-pdfa: descricao PDF/A -->") {
        let f = s[i..].find("</rdf:Description>").unwrap() + i + "</rdf:Description>".len();
        s.replace_range(i..f, "");
    }
    for campo in ["part", "conformance", "amd"] {
        let abre = format!("<pdfaid:{campo}");
        let fecha = format!("</pdfaid:{campo}>");
        while let Some(i) = s
            .find(&format!("{abre}>"))
            .or_else(|| s.find(&format!("{abre} ")))
        {
            let f = s[i..].find(&fecha).unwrap() + i + fecha.len();
            s.replace_range(i..f, "");
        }
    }
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace("> <", "><")
}

/// Tudo o que tem que ficar igual, já em texto comparável.
fn impressao(doc: &Document) -> Vec<(String, String)> {
    let paginas: HashMap<ObjectId, u32> =
        doc.get_pages().into_iter().map(|(n, id)| (id, n)).collect();
    let mut v = Vec::new();
    let info = doc.trailer.get(b"Info").unwrap();
    v.push(("Info".into(), canon(doc, &paginas, info, 0)));
    let cat = doc.catalog().unwrap();
    for k in [
        "Lang",
        "PageMode",
        "ViewerPreferences",
        "PageLabels",
        "Outlines",
        "Names",
    ] {
        let valor = cat
            .get(k.as_bytes())
            .map(|o| canon(doc, &paginas, o, 0))
            .unwrap_or_else(|_| "ausente".into());
        v.push((format!("Catálogo /{k}"), valor));
    }
    v.push(("XMP".into(), xmp_sem_pdfaid(&ler_xmp(doc))));
    for (n, id) in doc.get_pages() {
        let p = doc.get_dictionary(id).unwrap();
        for k in ["MediaBox", "CropBox", "Rotate", "Annots"] {
            let valor = p
                .get(k.as_bytes())
                .map(|o| canon(doc, &paginas, o, 0))
                .unwrap_or_else(|_| "ausente".into());
            v.push((format!("pág {n} /{k}"), valor));
        }
        // a imagem escaneada não pode ser redesenhada nem recomprimida
        if let Ok(xo) = p
            .get(b"Resources")
            .and_then(|r| doc.dereference(r))
            .and_then(|(_, r)| r.as_dict())
            .and_then(|r| r.get(b"XObject"))
            .and_then(|x| doc.dereference(x))
            .and_then(|(_, x)| x.as_dict())
        {
            for (nome, o) in xo.iter() {
                v.push((
                    format!("pág {n} imagem {}", String::from_utf8_lossy(nome)),
                    canon(doc, &paginas, o, 0),
                ));
            }
        }
    }
    v
}

fn conferir(caso: &str, antes: &Document, depois: &Document) {
    let a = impressao(antes);
    let d = impressao(depois);
    assert_eq!(a.len(), d.len(), "{caso}: estrutura diferente");
    for ((k, va), (_, vd)) in a.iter().zip(&d) {
        assert_eq!(va, vd, "{caso}: {k} mudou");
    }
}

fn pdfaid(doc: &Document) -> bool {
    ler_xmp(doc).contains("pdfaid:part")
}

fn intents(doc: &Document) -> usize {
    doc.catalog()
        .unwrap()
        .get(b"OutputIntents")
        .and_then(|o| o.as_array())
        .map(|a| a.len())
        .unwrap_or(0)
}

/// /F do link da página 1.
fn flag_link(doc: &Document) -> Option<i64> {
    let p1 = doc.get_pages()[&1];
    let annots = doc
        .get_dictionary(p1)
        .ok()?
        .get(b"Annots")
        .ok()?
        .as_array()
        .ok()?;
    let link = doc.get_dictionary(annots[0].as_reference().ok()?).ok()?;
    link.get(b"F").and_then(Object::as_i64).ok()
}

fn pasta() -> PathBuf {
    let d = std::env::temp_dir().join(format!("ocrpdfa-metadados-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn gravar(dir: &Path, nome: &str, bytes: &[u8]) -> PathBuf {
    let p = dir.join(nome);
    std::fs::write(&p, bytes).unwrap();
    p
}

fn abrir(p: &Path) -> Document {
    Document::load(p).unwrap()
}

#[test]
fn somente_pdfa_e_remover_pdfa_mantem_os_metadados() {
    let dir = pasta();
    let comum = gravar(&dir, "comum.pdf", &pdf_de_teste(false));
    let antes = abrir(&comum);

    let pdfa = dir.join("comum_pdfa.pdf");
    pipeline::converter_para_pdfa(&comum, &pdfa).unwrap();
    let depois = abrir(&pdfa);
    conferir("Somente PDF/A", &antes, &depois);
    assert!(pdfaid(&depois) && intents(&depois) == 1);
    // correções de PDF/A: campos próprios descritos e o link marcado para imprimir
    assert!(
        ler_xmp(&depois).contains("<pdfaSchema:prefix>"),
        "XMP sem descrição"
    );
    assert_eq!(flag_link(&depois), Some(4));
    assert_eq!(flag_link(&antes), None);

    // ida e volta: Remover PDF/A devolve o XMP e o catálogo como eram
    let volta = dir.join("comum_volta.pdf");
    pipeline::remover_pdfa(&pdfa, &volta).unwrap();
    let volta = abrir(&volta);
    conferir("Somente PDF/A + Remover PDF/A", &antes, &volta);
    assert!(!pdfaid(&volta) && intents(&volta) == 0);

    let ja = gravar(&dir, "ja_pdfa.pdf", &pdf_de_teste(true));
    let sem = dir.join("ja_pdfa_removido.pdf");
    pipeline::remover_pdfa(&ja, &sem).unwrap();
    conferir("Remover PDF/A", &abrir(&ja), &abrir(&sem));
    assert!(!pdfaid(&abrir(&sem)));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn ocr_mantem_os_metadados() {
    let Some(pdfium_dir) = std::env::var_os("PDFIUM_DIR") else {
        eprintln!("PDFIUM_DIR não definido: teste pulado");
        return;
    };
    let pdfium = render::carregar_pdfium(&PathBuf::from(pdfium_dir)).unwrap();
    let mut motor = Tesseract::new(MODELO_FAST, "por").unwrap();
    let dir = pasta();

    for (ja_pdfa, saida_pdfa) in [(false, true), (false, false), (true, true)] {
        let caso = format!("OCR (entrada PDF/A: {ja_pdfa}, saída PDF/A: {saida_pdfa})");
        let origem = gravar(
            &dir,
            &format!("e_{ja_pdfa}_{saida_pdfa}.pdf"),
            &pdf_de_teste(ja_pdfa),
        );
        let destino = dir.join(format!("s_{ja_pdfa}_{saida_pdfa}.pdf"));
        let op = Opcoes {
            dpi: 100,
            idioma: "por".into(),
            forcar_ocr: false,
            pdfa: saida_pdfa,
        };
        let r = pipeline::processar_arquivo(&pdfium, &mut motor, &origem, &destino, &op, |_, _| {})
            .unwrap();
        assert_eq!(
            (r.paginas, r.com_ocr),
            (2, 1),
            "{caso}: só a pág. escaneada passa pelo OCR"
        );
        let depois = abrir(&destino);
        conferir(&caso, &abrir(&origem), &depois);
        assert_eq!(
            pdfaid(&depois),
            ja_pdfa || saida_pdfa,
            "{caso}: marcação PDF/A"
        );
    }
    std::fs::remove_dir_all(&dir).ok();
}
