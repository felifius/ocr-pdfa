//! Camada de texto invisível anexada à página ORIGINAL (sem rasterizar de novo).
//!
//! Mesma técnica do renderizador de PDF do Tesseract: fonte Type0/CIDFontType2
//! "GlyphLessFont" (um glifo vazio), Identity-H com CID = unidade UTF-16BE e
//! ToUnicode identidade, texto em modo `3 Tr` (invisível) e `Tz` para casar a largura.

use anyhow::{Context, Result, bail, ensure};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream};

use crate::ocr::Palavra;

/// Fonte sem glifos do Tesseract (`tessdata/pdf.ttf`, Apache-2.0), 572 bytes.
static GLYPHLESS_TTF: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../assets/GlyphLessFont.ttf"
));

/// Largura de cada glifo em milésimos de em (DW da fonte).
const LARGURA_GLIFO: f32 = 500.0;
/// Limite de níveis ao subir pela árvore /Parent (proteção contra ciclos).
const MAX_NIVEIS: usize = 64;

/// Área visível da página e rotação, já resolvidas com herança da árvore de páginas.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Geometria {
    /// CropBox (ou MediaBox) normalizada: [x0, y0, x1, y1] com x0 < x1, y0 < y1.
    pub caixa: [f32; 4],
    /// 0, 90, 180 ou 270 (sentido horário, como no /Rotate).
    pub rotacao: u16,
}

impl Geometria {
    /// Tamanho da página como ela aparece na tela (largura, altura) em pontos.
    pub fn tamanho_exibido(&self) -> (f32, f32) {
        let (w, h) = (self.caixa[2] - self.caixa[0], self.caixa[3] - self.caixa[1]);
        if self.rotacao.is_multiple_of(180) {
            (w, h)
        } else {
            (h, w)
        }
    }

    /// Matriz `cm` que leva do espaço "exibido" (pontos, origem embaixo à esquerda,
    /// já girado como na tela) para o espaço do usuário da página.
    pub fn matriz_exibido_para_usuario(&self) -> [f32; 6] {
        let [x0, y0, x1, y1] = self.caixa;
        let (w, h) = (x1 - x0, y1 - y0);
        match self.rotacao {
            90 => [0.0, 1.0, -1.0, 0.0, x0 + w, y0],
            180 => [-1.0, 0.0, 0.0, -1.0, x0 + w, y0 + h],
            270 => [0.0, -1.0, 1.0, 0.0, x0, y0 + h],
            _ => [1.0, 0.0, 0.0, 1.0, x0, y0],
        }
    }
}

/// Lê CropBox/MediaBox/Rotate da página, subindo pelos /Parent quando herdados.
pub fn geometria(doc: &Document, pagina: ObjectId) -> Result<Geometria> {
    let caixa = match atributo_herdado(doc, pagina, b"CropBox")? {
        Some(obj) => retangulo(doc, obj)?,
        None => retangulo(
            doc,
            atributo_herdado(doc, pagina, b"MediaBox")?.context("página sem MediaBox")?,
        )?,
    };
    let rotacao = match atributo_herdado(doc, pagina, b"Rotate")? {
        Some(obj) => normalizar_rotacao(doc.dereference(obj)?.1.as_i64().unwrap_or(0)),
        None => 0,
    };
    Ok(Geometria { caixa, rotacao })
}

fn normalizar_rotacao(r: i64) -> u16 {
    match r.rem_euclid(360) {
        90 => 90,
        180 => 180,
        270 => 270,
        _ => 0, // valores fora de múltiplos de 90 são inválidos; leitores tratam como 0
    }
}

fn atributo_herdado<'a>(
    doc: &'a Document,
    pagina: ObjectId,
    chave: &[u8],
) -> Result<Option<&'a Object>> {
    let mut dict = doc.get_dictionary(pagina)?;
    for _ in 0..MAX_NIVEIS {
        if let Ok(v) = dict.get(chave) {
            return Ok(Some(v));
        }
        match dict.get(b"Parent") {
            Ok(pai) => dict = doc.dereference(pai)?.1.as_dict()?,
            Err(_) => return Ok(None),
        }
    }
    bail!("árvore de páginas profunda demais (ciclo?)")
}

fn retangulo(doc: &Document, obj: &Object) -> Result<[f32; 4]> {
    let arr = doc.dereference(obj)?.1.as_array()?;
    ensure!(arr.len() == 4, "retângulo com {} valores", arr.len());
    let mut v = [0f32; 4];
    for (i, o) in arr.iter().enumerate() {
        v[i] = doc.dereference(o)?.1.as_float()?;
    }
    let caixa = [
        v[0].min(v[2]),
        v[1].min(v[3]),
        v[0].max(v[2]),
        v[1].max(v[3]),
    ];
    ensure!(
        caixa[2] > caixa[0] && caixa[3] > caixa[1],
        "retângulo vazio"
    );
    Ok(caixa)
}

/// Monta o content stream da camada de texto.
///
/// `largura_px`/`altura_px` são as dimensões do bitmap em que o OCR rodou, que
/// cobre exatamente a página exibida (pdfium renderiza a CropBox já girada).
fn conteudo(
    palavras: &[Palavra],
    largura_px: u32,
    altura_px: u32,
    geo: &Geometria,
    fonte: &str,
) -> Vec<u8> {
    let (w_pt, h_pt) = geo.tamanho_exibido();
    let sx = w_pt / largura_px as f32;
    let sy = h_pt / altura_px as f32;
    let [a, b, c, d, e, f] = geo.matriz_exibido_para_usuario();

    let mut s = String::new();
    s.push_str(&format!(
        "q\n{} {} {} {} {} {} cm\nBT\n3 Tr\n",
        n(a),
        n(b),
        n(c),
        n(d),
        n(e),
        n(f)
    ));
    for p in palavras {
        let [l, t, r, bt] = p.bbox;
        let largura = (r - l) * sx;
        let tamanho = ((bt - t) * sy).max(1.0);
        let utf16: Vec<u16> = p.texto.encode_utf16().collect();
        if utf16.is_empty() || largura <= 0.0 {
            continue;
        }
        // Tz: escala horizontal para os N glifos (largura 500/1000 em) ocuparem a caixa.
        let tz = 100.0 * largura / (utf16.len() as f32 * LARGURA_GLIFO / 1000.0 * tamanho);
        let x = l * sx;
        let y = h_pt - bt * sy; // base da palavra; y cresce para cima no espaço exibido
        let mut hex = String::with_capacity(utf16.len() * 4 + 4);
        for u in utf16.iter().chain(std::iter::once(&0x20u16)) {
            hex.push_str(&format!("{u:04X}"));
        }
        s.push_str(&format!(
            "/{fonte} {} Tf {} Tz 1 0 0 1 {} {} Tm <{hex}> Tj\n",
            n(tamanho),
            n(tz),
            n(x),
            n(y)
        ));
    }
    s.push_str("ET\nQ\n");
    s.into_bytes()
}

/// Número para content stream: até 3 casas, sem notação científica, sem "-0".
fn n(v: f32) -> String {
    let s = format!("{v:.3}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" || s.is_empty() {
        "0".into()
    } else {
        s.into()
    }
}

/// Cria os objetos da fonte uma vez por documento e devolve o id do Type0.
pub fn adicionar_fonte(doc: &mut Document) -> Result<ObjectId> {
    let mut font_file = Stream::new(
        Dictionary::from_iter([("Length1", Object::Integer(GLYPHLESS_TTF.len() as i64))]),
        GLYPHLESS_TTF.to_vec(),
    );
    font_file.compress()?;
    let font_file = doc.add_object(font_file);

    let descritor = doc.add_object(Dictionary::from_iter([
        ("Type", Object::Name(b"FontDescriptor".to_vec())),
        ("FontName", Object::Name(b"GlyphLessFont".to_vec())),
        ("Flags", Object::Integer(5)),
        (
            "FontBBox",
            Object::Array(vec![
                0.into(),
                0.into(),
                (LARGURA_GLIFO as i64).into(),
                1000.into(),
            ]),
        ),
        ("ItalicAngle", Object::Integer(0)),
        ("Ascent", Object::Integer(1000)),
        ("Descent", Object::Integer(-1)),
        ("CapHeight", Object::Integer(1000)),
        ("StemV", Object::Integer(80)),
        ("FontFile2", Object::Reference(font_file)),
    ]));

    // CIDToGIDMap: todo CID -> glifo 1 (o glifo vazio).
    let mapa: Vec<u8> = (0..65536).flat_map(|_| [0u8, 1u8]).collect();
    let mut mapa = Stream::new(Dictionary::new(), mapa);
    mapa.compress()?;
    let mapa = doc.add_object(mapa);

    let cid = doc.add_object(Dictionary::from_iter([
        ("Type", Object::Name(b"Font".to_vec())),
        ("Subtype", Object::Name(b"CIDFontType2".to_vec())),
        ("BaseFont", Object::Name(b"GlyphLessFont".to_vec())),
        (
            "CIDSystemInfo",
            Object::Dictionary(Dictionary::from_iter([
                ("Registry", Object::string_literal("Adobe")),
                ("Ordering", Object::string_literal("Identity")),
                ("Supplement", Object::Integer(0)),
            ])),
        ),
        ("FontDescriptor", Object::Reference(descritor)),
        ("DW", Object::Integer(LARGURA_GLIFO as i64)),
        ("CIDToGIDMap", Object::Reference(mapa)),
    ]));

    let mut to_unicode = Stream::new(Dictionary::new(), cmap_to_unicode());
    to_unicode.compress()?;
    let to_unicode = doc.add_object(to_unicode);

    Ok(doc.add_object(Dictionary::from_iter([
        ("Type", Object::Name(b"Font".to_vec())),
        ("Subtype", Object::Name(b"Type0".to_vec())),
        ("BaseFont", Object::Name(b"GlyphLessFont".to_vec())),
        ("Encoding", Object::Name(b"Identity-H".to_vec())),
        (
            "DescendantFonts",
            Object::Array(vec![Object::Reference(cid)]),
        ),
        ("ToUnicode", Object::Reference(to_unicode)),
    ])))
}

/// ToUnicode identidade (CID = UTF-16BE). Em 256 faixas que só variam no último
/// byte, como a especificação pede para bfrange.
fn cmap_to_unicode() -> Vec<u8> {
    let mut s = String::from(
        "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n\
         /CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n\
         /CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n\
         1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n",
    );
    for bloco in 0..256u32 {
        if bloco % 100 == 0 {
            let n = (256 - bloco).min(100);
            s.push_str(&format!("{n} beginbfrange\n"));
        }
        s.push_str(&format!(
            "<{bloco:02X}00> <{bloco:02X}FF> <{bloco:02X}00>\n"
        ));
        if bloco % 100 == 99 || bloco == 255 {
            s.push_str("endbfrange\n");
        }
    }
    s.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
    s.into_bytes()
}

/// Anexa a camada à página: isola o conteúdo original em `q … Q` (para que um
/// estado gráfico deixado pelo original não desloque o texto), acrescenta o
/// stream de texto e registra a fonte nos recursos da página.
pub fn anexar(
    doc: &mut Document,
    pagina: ObjectId,
    fonte_id: ObjectId,
    palavras: &[Palavra],
    largura_px: u32,
    altura_px: u32,
) -> Result<()> {
    let geo = geometria(doc, pagina)?;
    let nome = registrar_fonte(doc, pagina, fonte_id)?;
    let conteudo = conteudo(palavras, largura_px, altura_px, &geo, &nome);

    let mut antes = doc
        .get_dictionary(pagina)?
        .get(b"Contents")
        .ok()
        // /Contents pode ser array direto, referência a um array ou a um stream.
        .map(|c| match doc.dereference(c) {
            Ok((_, Object::Array(a))) => a.clone(),
            _ => vec![c.clone()],
        })
        .unwrap_or_default();
    let abre = doc.add_object(Stream::new(Dictionary::new(), b"q\n".to_vec()));
    let mut texto = Stream::new(Dictionary::new(), [b"\nQ\n".as_slice(), &conteudo].concat());
    texto.compress()?;
    let texto = doc.add_object(texto);

    let mut novo = Vec::with_capacity(antes.len() + 2);
    novo.push(Object::Reference(abre));
    novo.append(&mut antes);
    novo.push(Object::Reference(texto));
    doc.get_dictionary_mut(pagina)?
        .set("Contents", Object::Array(novo));
    Ok(())
}

/// Põe a fonte em /Resources/Font da página com um nome que não colida.
/// Se os recursos são herdados do /Parent, copia-os para a página antes
/// (para não afetar outras páginas nem perder os herdados).
fn registrar_fonte(doc: &mut Document, pagina: ObjectId, fonte_id: ObjectId) -> Result<String> {
    // 1) Garante /Resources na própria página (direto ou referência).
    if !doc.get_dictionary(pagina)?.has(b"Resources") {
        let herdado = match atributo_herdado(doc, pagina, b"Resources")? {
            Some(obj) => doc.dereference(obj)?.1.as_dict()?.clone(),
            None => Dictionary::new(),
        };
        doc.get_dictionary_mut(pagina)?
            .set("Resources", Object::Dictionary(herdado));
    }

    // 2) Localiza o dicionário /Font (pode estar inline, por referência, ou ausente).
    let res_ref = doc
        .get_dictionary(pagina)?
        .get(b"Resources")?
        .as_reference()
        .ok();
    let font_ref = {
        let res = match res_ref {
            Some(id) => doc.get_dictionary(id)?,
            None => doc.get_dictionary(pagina)?.get(b"Resources")?.as_dict()?,
        };
        res.get(b"Font").ok().and_then(|f| f.as_reference().ok())
    };

    let fontes: &mut Dictionary = match (font_ref, res_ref) {
        (Some(fid), _) => doc.get_dictionary_mut(fid)?,
        (None, Some(rid)) => obter_ou_criar_font(doc.get_dictionary_mut(rid)?)?,
        (None, None) => obter_ou_criar_font(
            doc.get_dictionary_mut(pagina)?
                .get_mut(b"Resources")?
                .as_dict_mut()?,
        )?,
    };

    // 3) Nome livre: GlyphLessOCR, GlyphLessOCR1, ... (reaproveita se já aponta para a mesma fonte).
    let mut nome = String::from("GlyphLessOCR");
    let mut i = 0;
    while let Ok(existente) = fontes.get(nome.as_bytes()) {
        if existente.as_reference().ok() == Some(fonte_id) {
            return Ok(nome);
        }
        i += 1;
        nome = format!("GlyphLessOCR{i}");
    }
    fontes.set(nome.as_bytes(), Object::Reference(fonte_id));
    Ok(nome)
}

fn obter_ou_criar_font(res: &mut Dictionary) -> Result<&mut Dictionary> {
    if !res.has(b"Font") {
        res.set("Font", Object::Dictionary(Dictionary::new()));
    }
    Ok(res.get_mut(b"Font")?.as_dict_mut()?)
}

#[cfg(test)]
mod testes {
    use super::*;

    fn geo(caixa: [f32; 4], rotacao: u16) -> Geometria {
        Geometria { caixa, rotacao }
    }

    fn aplicar(m: [f32; 6], x: f32, y: f32) -> (f32, f32) {
        (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
    }

    #[test]
    fn matriz_leva_cantos_exibidos_aos_cantos_certos() {
        // Página 600x800 com origem deslocada (100, 50).
        let caixa = [100.0, 50.0, 700.0, 850.0];
        // Canto superior esquerdo exibido (0, H) deve cair no canto da página
        // que aparece em cima à esquerda depois da rotação horária.
        let casos = [
            (0, (100.0, 850.0)),   // sem rotação: topo-esquerda
            (90, (100.0, 50.0)),   // 90° horário: o canto inferior-esquerdo sobe para topo-esquerda
            (180, (700.0, 50.0)),  // 180°: inferior-direito
            (270, (700.0, 850.0)), // 270°: superior-direito
        ];
        for (r, esperado) in casos {
            let g = geo(caixa, r);
            let (_, h) = g.tamanho_exibido();
            let p = aplicar(g.matriz_exibido_para_usuario(), 0.0, h);
            assert_eq!(p, esperado, "rotação {r}");
        }
    }

    #[test]
    fn tamanho_exibido_troca_lados_em_90_e_270() {
        assert_eq!(
            geo([0.0, 0.0, 600.0, 800.0], 0).tamanho_exibido(),
            (600.0, 800.0)
        );
        assert_eq!(
            geo([0.0, 0.0, 600.0, 800.0], 90).tamanho_exibido(),
            (800.0, 600.0)
        );
        assert_eq!(
            geo([0.0, 0.0, 600.0, 800.0], 270).tamanho_exibido(),
            (800.0, 600.0)
        );
    }

    #[test]
    fn rotacao_normaliza_negativos_e_invalidos() {
        assert_eq!(normalizar_rotacao(-90), 270);
        assert_eq!(normalizar_rotacao(450), 90);
        assert_eq!(normalizar_rotacao(45), 0);
    }

    #[test]
    fn numeros_sem_notacao_cientifica() {
        assert_eq!(n(0.0001), "0");
        assert_eq!(n(-0.0001), "0");
        assert_eq!(n(12.5), "12.5");
        assert_eq!(n(1e7), "10000000");
    }

    #[test]
    fn conteudo_codifica_utf16_com_espaco_e_tz() {
        let p = Palavra {
            texto: "Ação".into(),
            bbox: [0.0, 0.0, 100.0, 50.0],
            confianca: 90.0,
        };
        // bitmap 100x100 px numa página 100x100 pt: 1 px = 1 pt
        let c = String::from_utf8(conteudo(
            &[p],
            100,
            100,
            &geo([0.0, 0.0, 100.0, 100.0], 0),
            "F",
        ))
        .unwrap();
        assert!(c.contains("<004100E700E3006F0020> Tj"), "{c}");
        // 4 glifos × 0,5 em × 50 pt = 100 pt → Tz 100
        assert!(c.contains("/F 50 Tf 100 Tz 1 0 0 1 0 50 Tm"), "{c}");
        assert!(c.contains("3 Tr"));
    }

    #[test]
    fn geometria_herda_mediabox_e_rotate_do_pai() {
        let mut doc = Document::with_version("1.7");
        let pages_id = doc.new_object_id();
        let page_id = doc.add_object(Dictionary::from_iter([
            ("Type", Object::Name(b"Page".to_vec())),
            ("Parent", Object::Reference(pages_id)),
        ]));
        doc.objects.insert(
            pages_id,
            Object::Dictionary(Dictionary::from_iter([
                ("Type", Object::Name(b"Pages".to_vec())),
                ("Kids", Object::Array(vec![Object::Reference(page_id)])),
                ("Count", Object::Integer(1)),
                (
                    "MediaBox",
                    Object::Array(vec![0.into(), 0.into(), 612.into(), Object::Real(792.0)]),
                ),
                ("Rotate", Object::Integer(-90)),
            ])),
        );
        assert_eq!(
            geometria(&doc, page_id).unwrap(),
            geo([0.0, 0.0, 612.0, 792.0], 270)
        );
    }

    #[test]
    fn anexar_mantem_conteudo_quando_contents_e_referencia_a_array() {
        let mut doc = Document::with_version("1.7");
        let original = doc.add_object(Stream::new(Dictionary::new(), b"0 0 m".to_vec()));
        let array = doc.add_object(Object::Array(vec![Object::Reference(original)]));
        let page_id = doc.add_object(Dictionary::from_iter([
            ("Type", Object::Name(b"Page".to_vec())),
            (
                "MediaBox",
                Object::Array(vec![0.into(), 0.into(), 100.into(), 100.into()]),
            ),
            ("Contents", Object::Reference(array)),
        ]));
        let fonte = adicionar_fonte(&mut doc).unwrap();
        anexar(&mut doc, page_id, fonte, &[], 100, 100).unwrap();
        let contents = doc.get_dictionary(page_id).unwrap().get(b"Contents").unwrap();
        let itens = contents.as_array().unwrap();
        // q, stream original, texto: o original não pode virar referência ao array.
        assert_eq!(itens.len(), 3);
        assert_eq!(itens[1], Object::Reference(original));
    }

    #[test]
    fn registrar_fonte_copia_recursos_herdados_e_evita_colisao() {
        let mut doc = Document::with_version("1.7");
        let pages_id = doc.new_object_id();
        let outra_fonte = doc.add_object(Dictionary::new());
        let page_id = doc.add_object(Dictionary::from_iter([
            ("Type", Object::Name(b"Page".to_vec())),
            ("Parent", Object::Reference(pages_id)),
        ]));
        doc.objects.insert(
            pages_id,
            Object::Dictionary(Dictionary::from_iter([
                ("Type", Object::Name(b"Pages".to_vec())),
                ("Kids", Object::Array(vec![Object::Reference(page_id)])),
                ("Count", Object::Integer(1)),
                (
                    "Resources",
                    Object::Dictionary(Dictionary::from_iter([(
                        "Font",
                        Object::Dictionary(Dictionary::from_iter([(
                            "GlyphLessOCR",
                            Object::Reference(outra_fonte),
                        )])),
                    )])),
                ),
            ])),
        );
        let fonte = doc.add_object(Dictionary::new());
        assert_eq!(
            registrar_fonte(&mut doc, page_id, fonte).unwrap(),
            "GlyphLessOCR1"
        );
        // a página ganhou recursos próprios, com a fonte herdada preservada
        let res = doc
            .get_dictionary(page_id)
            .unwrap()
            .get(b"Resources")
            .unwrap()
            .as_dict()
            .unwrap();
        let fontes = res.get(b"Font").unwrap().as_dict().unwrap();
        assert!(fontes.has(b"GlyphLessOCR") && fontes.has(b"GlyphLessOCR1"));
        // chamar de novo reaproveita o mesmo nome
        assert_eq!(
            registrar_fonte(&mut doc, page_id, fonte).unwrap(),
            "GlyphLessOCR1"
        );
    }
}
