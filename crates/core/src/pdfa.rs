//! Marcação PDF/A-2b (aplicar e remover), portada de `ocr_local.py`
//! (`_marcar_pdfa`, `_remover_marcadores_pdfa`, `converter_para_pdfa`, `remover_pdfa`).
//!
//! Como no Python, é uma marcação: XMP com `pdfaid` + OutputIntent sRGB. Não converte
//! o conteúdo; o que for incompatível (ex.: fonte não incorporada) volta como aviso.
//! Melhorias em relação ao Python, todas exigidas pelo veraPDF:
//! - sem XMP, o XMP novo leva os metadados do /Info (senão fica "inconsistente");
//! - o stream de metadados é gravado sem compressão (regra 6.6.2.1);
//! - o trailer ganha /ID se não tiver;
//! - a remoção também tira `pdfaid` escrito como atributo (`pdfaid:part="2"`).

use std::collections::HashSet;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use anyhow::Result;
use lopdf::{Dictionary, Document, Object, ObjectId, Stream, decode_text_string};

/// Perfil sRGB v2 compacto (CC0, saucecontrol/Compact-ICC-Profiles).
static PERFIL_SRGB: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../assets/sRGB-v2-micro.icc"
));

const NS_PDFAID: &str = "http://www.aiim.org/pdfa/ns/id/";
const CAMPOS_PDFAID: [&str; 3] = ["part", "conformance", "amd"];

/// O PDF já tem a marcação PDF/A no XMP? (igual a `_ja_e_pdfa`)
pub fn ja_e_pdfa(doc: &Document) -> bool {
    ler_xmp(doc).is_some_and(|x| x.contains("pdfaid:part"))
}

/// Resultado de [`aplicar`].
#[derive(Debug, Default, Clone)]
pub struct Marcacao {
    /// O que pode impedir a conformidade e não tem conserto automático
    /// (vira "⚠ Conferir" na tela). O arquivo é gravado mesmo assim, como no Python.
    pub avisos: Vec<String>,
    /// O que foi ajustado sozinho para passar no PDF/A (só metadado, não muda a
    /// página). Informativo.
    pub correcoes: Vec<String>,
}

/// Marca o documento como PDF/A-2b, confere os problemas conhecidos e corrige
/// sozinho os que são só metadado.
pub fn aplicar(doc: &mut Document) -> Result<Marcacao> {
    let mut m = Marcacao::default();
    if doc.trailer.has(b"Encrypt") {
        m.avisos
            .push("PDF criptografado: PDF/A não permite criptografia".into());
    }

    let mut xmp = match ler_xmp(doc) {
        Some(x) => injetar_pdfaid(&x),
        None => xmp_de_info(doc),
    };
    if let Some((novo, prefixos)) = descrever_campos_proprios(&xmp) {
        xmp = novo;
        m.correcoes.push(format!(
            "campos próprios do XMP descritos para o PDF/A ({})",
            prefixos.join(", ")
        ));
    }
    gravar_xmp(doc, xmp);

    acrescentar_perfil_srgb(doc, &mut m)?;
    garantir_id(doc);
    anotacoes(doc, &mut m);
    m.avisos.extend(anexos(doc));
    m.avisos.extend(fontes_nao_incorporadas(doc));
    Ok(m)
}

/// Acrescenta o OutputIntent sRGB sem apagar os perfis que o PDF já tinha (o
/// Python trocava a lista inteira). Se já houver um `/GTS_PDFA1`, usa o dele.
fn acrescentar_perfil_srgb(doc: &mut Document, m: &mut Marcacao) -> Result<()> {
    let existentes: Vec<Object> = catalogo(doc)?
        .get(b"OutputIntents")
        .ok()
        .and_then(|o| doc.dereference(o).ok())
        .and_then(|(_, o)| o.as_array().ok())
        .cloned()
        .unwrap_or_default();
    let tipo = |item: &Object| -> Vec<u8> {
        doc.dereference(item)
            .ok()
            .and_then(|(_, d)| d.as_dict().ok())
            .and_then(|d| d.get(b"S").ok())
            .and_then(|s| s.as_name().ok())
            .map(<[u8]>::to_vec)
            .unwrap_or_default()
    };
    if existentes.iter().any(|i| tipo(i) == b"GTS_PDFA1") {
        return Ok(());
    }
    // O PDF/A pede que todos os OutputIntents apontem para o MESMO perfil. Se o PDF
    // já tem um perfil RGB, o nosso aponta para ele; se é de outro tipo (CMYK de
    // gráfica), fica o aviso.
    let perfis: Vec<(Option<ObjectId>, i64)> = existentes
        .iter()
        .filter_map(|i| {
            let d = doc.dereference(i).ok()?.1.as_dict().ok()?;
            let perfil = d.get(b"DestOutputProfile").ok()?;
            let n = doc
                .dereference(perfil)
                .ok()
                .and_then(|(_, p)| p.as_stream().ok())
                .and_then(|p| p.dict.get(b"N").and_then(Object::as_i64).ok())
                .unwrap_or(0);
            Some((perfil.as_reference().ok(), n))
        })
        .collect();
    let reaproveitar = match perfis.as_slice() {
        [] => None,
        [(Some(id), 3), resto @ ..] if resto.iter().all(|(r, _)| *r == Some(*id)) => Some(*id),
        _ => {
            m.avisos.push(format!(
                "o PDF já tinha um perfil de cor próprio ({}), mantido; o PDF/A pede que todos os perfis sejam iguais",
                existentes.iter().map(|i| String::from_utf8_lossy(&tipo(i)).into_owned()).collect::<Vec<_>>().join(", ")
            ));
            None
        }
    };
    let icc = match reaproveitar {
        Some(id) => {
            m.correcoes
                .push("usado o perfil de cor RGB que o PDF já tinha (mantido)".into());
            id
        }
        None => doc.add_object(Stream::new(
            Dictionary::from_iter([("N", Object::Integer(3))]),
            PERFIL_SRGB.to_vec(),
        )),
    };
    let intento = Dictionary::from_iter([
        ("Type", Object::Name(b"OutputIntent".to_vec())),
        ("S", Object::Name(b"GTS_PDFA1".to_vec())),
        ("Info", Object::string_literal("sRGB IEC61966-2.1")),
        (
            "OutputConditionIdentifier",
            Object::string_literal("sRGB IEC61966-2.1"),
        ),
        ("DestOutputProfile", Object::Reference(icc)),
    ]);
    let mut lista = existentes;
    lista.push(Object::Dictionary(intento));
    catalogo_mut(doc)?.set("OutputIntents", Object::Array(lista));
    Ok(())
}

/// Remove SÓ os marcadores de PDF/A: `pdfaid` do XMP e OutputIntents `/GTS_PDFA1`.
/// O resto dos metadados fica intacto.
pub fn remover(doc: &mut Document) -> Result<()> {
    if let Some(xmp) = ler_xmp(doc) {
        gravar_xmp(doc, remover_descricao(&remover_pdfaid(&xmp)));
    }
    let restantes: Option<Vec<Object>> = catalogo(doc)?
        .get(b"OutputIntents")
        .ok()
        .and_then(|o| doc.dereference(o).ok())
        .and_then(|(_, o)| o.as_array().ok())
        .map(|arr| {
            arr.iter()
                .filter(|item| {
                    let s = doc
                        .dereference(item)
                        .ok()
                        .and_then(|(_, d)| d.as_dict().ok())
                        .and_then(|d| d.get(b"S").ok())
                        .and_then(|s| s.as_name().ok());
                    s != Some(b"GTS_PDFA1".as_slice())
                })
                .cloned()
                .collect()
        });
    if let Some(restantes) = restantes {
        let cat = catalogo_mut(doc)?;
        if restantes.is_empty() {
            cat.remove(b"OutputIntents");
        } else {
            cat.set("OutputIntents", Object::Array(restantes));
        }
    }
    Ok(())
}

fn catalogo(doc: &Document) -> Result<&Dictionary> {
    Ok(doc.catalog()?)
}

fn catalogo_mut(doc: &mut Document) -> Result<&mut Dictionary> {
    Ok(doc.catalog_mut()?)
}

fn ler_xmp(doc: &Document) -> Option<String> {
    let meta = catalogo(doc).ok()?.get(b"Metadata").ok()?;
    let stream = doc.dereference(meta).ok()?.1.as_stream().ok()?;
    let bytes = stream
        .decompressed_content()
        .unwrap_or_else(|_| stream.content.clone());
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// Novo stream /Metadata, sempre sem /Filter (exigência do PDF/A).
fn gravar_xmp(doc: &mut Document, xmp: String) {
    let stream = Stream::new(
        Dictionary::from_iter([
            ("Type", Object::Name(b"Metadata".to_vec())),
            ("Subtype", Object::Name(b"XML".to_vec())),
        ]),
        xmp.into_bytes(),
    )
    .with_compression(false);
    let id = doc.add_object(stream);
    if let Ok(cat) = catalogo_mut(doc) {
        cat.set("Metadata", Object::Reference(id));
    }
}

fn marcadores() -> String {
    format!(
        "<pdfaid:part xmlns:pdfaid=\"{NS_PDFAID}\">2</pdfaid:part>\
         <pdfaid:conformance xmlns:pdfaid=\"{NS_PDFAID}\">B</pdfaid:conformance>"
    )
}

/// Insere `pdfaid:part=2` e `conformance=B` no XMP existente, sem tocar no resto
/// (igual a `_injetar_pdfaid_no_xmp`). Se já tem `pdfaid:part`, não mexe.
fn injetar_pdfaid(xmp: &str) -> String {
    if xmp.contains("pdfaid:part") {
        return xmp.to_owned();
    }
    let Some(inicio) = xmp.find("<rdf:Description") else {
        return pacote_xmp(&marcadores());
    };
    let Some(fim_rel) = xmp[inicio..].find('>') else {
        return pacote_xmp(&marcadores());
    };
    let fim = inicio + fim_rel;
    if xmp[..fim].ends_with('/') {
        // <rdf:Description .../> vira <rdf:Description ...>marcadores</rdf:Description>
        format!(
            "{}>{}</rdf:Description>{}",
            &xmp[..fim - 1],
            marcadores(),
            &xmp[fim + 1..]
        )
    } else {
        format!("{}{}{}", &xmp[..=fim], marcadores(), &xmp[fim + 1..])
    }
}

/// Tira `pdfaid:part|conformance|amd` em forma de elemento e de atributo.
fn remover_pdfaid(xmp: &str) -> String {
    let mut s = xmp.to_owned();
    for campo in CAMPOS_PDFAID {
        let abre = format!("<pdfaid:{campo}");
        let fecha = format!("</pdfaid:{campo}>");
        while let Some(i) = s.find(&abre) {
            let depois = &s[i + abre.len()..];
            // garante que é exatamente o campo (ex.: não casar "pdfaid:partX")
            if !depois.starts_with([' ', '>', '/', '\t', '\n', '\r']) {
                break;
            }
            let Some(fim_tag) = depois.find('>') else {
                break;
            };
            let fim = if depois[..fim_tag].ends_with('/') {
                i + abre.len() + fim_tag + 1
            } else if let Some(f) = s[i..].find(&fecha) {
                i + f + fecha.len()
            } else {
                break;
            };
            s.replace_range(i..fim, "");
        }
        // forma de atributo: pdfaid:part="2" ou pdfaid:part='2'
        let attr = format!("pdfaid:{campo}=");
        while let Some(i) = s.find(&attr) {
            let aspas = s[i + attr.len()..].chars().next();
            let Some(q @ ('"' | '\'')) = aspas else { break };
            let ini_val = i + attr.len() + 1;
            let Some(f) = s[ini_val..].find(q) else { break };
            let mut ini = i;
            while ini > 0 && s.as_bytes()[ini - 1].is_ascii_whitespace() {
                ini -= 1;
            }
            s.replace_range(ini..ini_val + f + 1, "");
        }
    }
    s
}

fn pacote_xmp(corpo: &str) -> String {
    format!(
        "<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n\
         <x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\n\
         <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n\
         <rdf:Description rdf:about=\"\" \
         xmlns:dc=\"http://purl.org/dc/elements/1.1/\" \
         xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\" \
         xmlns:pdf=\"http://ns.adobe.com/pdf/1.3/\">{corpo}</rdf:Description>\n\
         </rdf:RDF>\n</x:xmpmeta>\n<?xpacket end=\"w\"?>"
    )
}

/// XMP mínimo que espelha o /Info (o veraPDF exige que os dois concordem).
fn xmp_de_info(doc: &Document) -> String {
    let mut corpo = marcadores();
    let info = doc
        .trailer
        .get(b"Info")
        .ok()
        .and_then(|i| doc.dereference(i).ok())
        .and_then(|(_, i)| i.as_dict().ok());
    if let Some(info) = info {
        let texto = |k: &[u8]| {
            info.get(k)
                .ok()
                .and_then(|o| doc.dereference(o).ok())
                .and_then(|(_, o)| decode_text_string(o).ok())
                .filter(|s| !s.is_empty())
        };
        if let Some(v) = texto(b"Title") {
            corpo += &format!(
                "<dc:title><rdf:Alt><rdf:li xml:lang=\"x-default\">{}</rdf:li></rdf:Alt></dc:title>",
                esc(&v)
            );
        }
        if let Some(v) = texto(b"Author") {
            corpo += &format!(
                "<dc:creator><rdf:Seq><rdf:li>{}</rdf:li></rdf:Seq></dc:creator>",
                esc(&v)
            );
        }
        if let Some(v) = texto(b"Subject") {
            corpo += &format!(
                "<dc:description><rdf:Alt><rdf:li xml:lang=\"x-default\">{}</rdf:li></rdf:Alt></dc:description>",
                esc(&v)
            );
        }
        if let Some(v) = texto(b"Keywords") {
            corpo += &format!("<pdf:Keywords>{}</pdf:Keywords>", esc(&v));
        }
        if let Some(v) = texto(b"Creator") {
            corpo += &format!("<xmp:CreatorTool>{}</xmp:CreatorTool>", esc(&v));
        }
        if let Some(v) = texto(b"Producer") {
            corpo += &format!("<pdf:Producer>{}</pdf:Producer>", esc(&v));
        }
        if let Some(v) = texto(b"CreationDate").and_then(|d| data_pdf_para_xmp(&d)) {
            corpo += &format!("<xmp:CreateDate>{v}</xmp:CreateDate>");
        }
        if let Some(v) = texto(b"ModDate").and_then(|d| data_pdf_para_xmp(&d)) {
            corpo += &format!("<xmp:ModifyDate>{v}</xmp:ModifyDate>");
        }
    }
    pacote_xmp(&corpo)
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// "D:20231231120000-03'00'" -> "2023-12-31T12:00:00-03:00". Campos ausentes
/// assumem o padrão do PDF (mês/dia 01, hora 00). Sem fuso -> sem sufixo.
fn data_pdf_para_xmp(d: &str) -> Option<String> {
    let d = d.trim().strip_prefix("D:").unwrap_or(d.trim());
    let digitos: String = d.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digitos.len() < 4 {
        return None;
    }
    let campo = |ini: usize, padrao: &str| digitos.get(ini..ini + 2).unwrap_or(padrao).to_owned();
    let mut s = format!(
        "{}-{}-{}T{}:{}:{}",
        &digitos[..4],
        campo(4, "01"),
        campo(6, "01"),
        campo(8, "00"),
        campo(10, "00"),
        campo(12, "00")
    );
    let resto = &d[digitos.len()..];
    match resto.chars().next() {
        Some('Z') => s.push('Z'),
        Some(sinal @ ('+' | '-')) => {
            let fuso: String = resto[1..].chars().filter(|c| c.is_ascii_digit()).collect();
            if fuso.len() >= 2 {
                let mm = fuso.get(2..4).unwrap_or("00");
                s += &format!("{sinal}{}:{mm}", &fuso[..2]);
            }
        }
        _ => {}
    }
    Some(s)
}

/// PDF/A exige /ID no trailer. Gera um a partir do conteúdo (não precisa ser
/// criptográfico, só estável e único o bastante).
fn garantir_id(doc: &mut Document) {
    if doc.trailer.has(b"ID") {
        return;
    }
    let mut h = DefaultHasher::new();
    doc.max_id.hash(&mut h);
    std::time::SystemTime::now().hash(&mut h);
    format!("{:?}", doc.trailer).hash(&mut h);
    let a = h.finish();
    a.rotate_left(17).hash(&mut h);
    let b = h.finish();
    let id: Vec<u8> = [a.to_be_bytes(), b.to_be_bytes()].concat();
    let s = Object::String(id, lopdf::StringFormat::Hexadecimal);
    doc.trailer.set("ID", Object::Array(vec![s.clone(), s]));
}

/// Esquemas que o PDF/A-2 já conhece (XMP 2005); campos de outros namespaces
/// precisam de uma descrição ("extension schema") no próprio XMP.
const NS_CONHECIDOS: [&str; 30] = [
    "adobe:ns:meta/",
    "http://www.w3.org/1999/02/22-rdf-syntax-ns#",
    "http://www.w3.org/XML/1998/namespace",
    "http://purl.org/dc/elements/1.1/",
    "http://ns.adobe.com/xap/1.0/",
    "http://ns.adobe.com/xap/1.0/rights/",
    "http://ns.adobe.com/xap/1.0/mm/",
    "http://ns.adobe.com/xap/1.0/bj/",
    "http://ns.adobe.com/xap/1.0/t/pg/",
    "http://ns.adobe.com/xmp/1.0/DynamicMedia/",
    "http://ns.adobe.com/pdf/1.3/",
    "http://ns.adobe.com/photoshop/1.0/",
    "http://ns.adobe.com/camera-raw-settings/1.0/",
    "http://ns.adobe.com/tiff/1.0/",
    "http://ns.adobe.com/exif/1.0/",
    "http://ns.adobe.com/exif/1.0/aux/",
    "http://ns.adobe.com/xap/1.0/sType/ResourceRef#",
    "http://ns.adobe.com/xap/1.0/sType/ResourceEvent#",
    "http://ns.adobe.com/xap/1.0/sType/Version#",
    "http://ns.adobe.com/xap/1.0/sType/Job#",
    "http://ns.adobe.com/xap/1.0/sType/Dimensions#",
    "http://ns.adobe.com/xap/1.0/sType/Font#",
    "http://ns.adobe.com/xap/1.0/g/",
    "http://ns.adobe.com/xap/1.0/g/img/",
    "http://ns.adobe.com/xmp/Identifier/qual/1.0/",
    NS_PDFAID,
    "http://www.aiim.org/pdfa/ns/extension/",
    "http://www.aiim.org/pdfa/ns/schema#",
    "http://www.aiim.org/pdfa/ns/property#",
    "http://www.aiim.org/pdfa/ns/type#",
];

/// Marca o bloco de descrição que nós acrescentamos (para o Remover PDF/A tirar
/// só o nosso e devolver o XMP como era).
const MARCA_DESCRICAO: &str = "<!-- ocr-pdfa: descricao PDF/A -->";

/// Pares (prefixo, namespace) declarados no XMP com `xmlns:prefixo="..."`.
fn namespaces(xmp: &str) -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = Vec::new();
    let mut resto = xmp;
    while let Some(i) = resto.find("xmlns:") {
        resto = &resto[i + 6..];
        let Some(igual) = resto.find('=') else { break };
        let prefixo = resto[..igual].trim().to_owned();
        let depois = resto[igual + 1..].trim_start();
        let Some(q @ ('"' | '\'')) = depois.chars().next() else {
            continue;
        };
        let Some(fim) = depois[1..].find(q) else {
            break;
        };
        let uri = depois[1..1 + fim].to_owned();
        if !prefixo.is_empty() && !v.iter().any(|(p, u)| *p == prefixo && *u == uri) {
            v.push((prefixo, uri));
        }
    }
    v
}

/// Propriedades `prefixo:Nome` usadas como elemento ou atributo, com o tipo XMP.
fn propriedades(xmp: &str, prefixo: &str) -> Vec<(String, &'static str)> {
    let eh_nome = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-' | '.');
    let mut v: Vec<(String, &'static str)> = Vec::new();
    let marca = format!("{prefixo}:");
    let mut pos = 0;
    while let Some(i) = xmp[pos..].find(&marca) {
        let ini = pos + i;
        pos = ini + marca.len();
        let antes = xmp[..ini].chars().next_back();
        let nome: String = xmp[pos..].chars().take_while(|&c| eh_nome(c)).collect();
        if nome.is_empty() {
            continue;
        }
        let depois = &xmp[pos + nome.len()..];
        let tipo = match antes {
            // elemento: o tipo vem do primeiro filho
            Some('<') => {
                let conteudo = depois
                    .find('>')
                    .map(|f| depois[f + 1..].trim_start())
                    .unwrap_or("");
                if conteudo.starts_with("<rdf:Bag") {
                    "bag Text"
                } else if conteudo.starts_with("<rdf:Seq") {
                    "seq Text"
                } else if conteudo.starts_with("<rdf:Alt") {
                    "Lang Alt"
                } else {
                    "Text"
                }
            }
            // atributo: prefixo:Nome="valor"
            Some(c) if c.is_whitespace() && depois.trim_start().starts_with('=') => "Text",
            _ => continue,
        };
        if !v.iter().any(|(n, _)| *n == nome) {
            v.push((nome, tipo));
        }
    }
    v
}

/// Acrescenta a descrição PDF/A dos campos de namespaces próprios (ex.: "Setor",
/// "Caixa" de um sistema de arquivo). Sem isso o veraPDF reprova (6.6.2.3.1).
/// Não mexe nos campos; só os descreve num bloco à parte. Devolve o XMP novo e os
/// prefixos descritos, ou `None` se não havia nada a descrever.
fn descrever_campos_proprios(xmp: &str) -> Option<(String, Vec<String>)> {
    if xmp.contains("pdfaExtension:schemas") {
        return None; // o PDF já traz descrições: não mexemos
    }
    let fim_rdf = xmp.rfind("</rdf:RDF>")?;
    let mut esquemas = String::new();
    let mut descritos = Vec::new();
    let mut vistos: Vec<String> = Vec::new();
    for (prefixo, uri) in namespaces(xmp) {
        if NS_CONHECIDOS.contains(&uri.as_str()) || vistos.contains(&uri) {
            continue;
        }
        vistos.push(uri.clone());
        let props = propriedades(xmp, &prefixo);
        if props.is_empty() {
            continue;
        }
        let mut lista = String::new();
        for (nome, tipo) in props {
            lista += &format!(
                "<rdf:li rdf:parseType=\"Resource\">\
                 <pdfaProperty:name>{nome}</pdfaProperty:name>\
                 <pdfaProperty:valueType>{tipo}</pdfaProperty:valueType>\
                 <pdfaProperty:category>external</pdfaProperty:category>\
                 <pdfaProperty:description>campo preservado do original</pdfaProperty:description>\
                 </rdf:li>"
            );
        }
        esquemas += &format!(
            "<rdf:li rdf:parseType=\"Resource\">\
             <pdfaSchema:schema>{p}</pdfaSchema:schema>\
             <pdfaSchema:namespaceURI>{u}</pdfaSchema:namespaceURI>\
             <pdfaSchema:prefix>{p}</pdfaSchema:prefix>\
             <pdfaSchema:property><rdf:Seq>{lista}</rdf:Seq></pdfaSchema:property>\
             </rdf:li>",
            p = esc(&prefixo),
            u = esc(&uri)
        );
        descritos.push(prefixo);
    }
    if descritos.is_empty() {
        return None;
    }
    let bloco = format!(
        "{MARCA_DESCRICAO}<rdf:Description rdf:about=\"\" \
         xmlns:pdfaExtension=\"http://www.aiim.org/pdfa/ns/extension/\" \
         xmlns:pdfaSchema=\"http://www.aiim.org/pdfa/ns/schema#\" \
         xmlns:pdfaProperty=\"http://www.aiim.org/pdfa/ns/property#\">\
         <pdfaExtension:schemas><rdf:Bag>{esquemas}</rdf:Bag></pdfaExtension:schemas>\
         </rdf:Description>"
    );
    Some((
        format!("{}{bloco}{}", &xmp[..fim_rdf], &xmp[fim_rdf..]),
        descritos,
    ))
}

/// Tira o bloco que [`descrever_campos_proprios`] acrescentou.
fn remover_descricao(xmp: &str) -> String {
    let Some(i) = xmp.find(MARCA_DESCRICAO) else {
        return xmp.to_owned();
    };
    let fecha = "</rdf:Description>";
    match xmp[i..].find(fecha) {
        Some(f) => format!("{}{}", &xmp[..i], &xmp[i + f + fecha.len()..]),
        None => xmp.to_owned(),
    }
}

/// PDF/A: toda anotação (link, comentário, carimbo...) tem que estar marcada para
/// imprimir e não pode estar oculta. Ligar "imprimir" é seguro e é feito aqui;
/// anotação oculta fica como aviso (mostrar mudaria o que se vê na página).
fn anotacoes(doc: &mut Document, m: &mut Marcacao) {
    const IMPRIMIR: i64 = 4;
    const OCULTA: i64 = 1 | 2 | 32 | 256; // Invisible, Hidden, NoView, ToggleNoView
    let mut ids = Vec::new();
    for (_, pagina) in doc.get_pages() {
        let Some(lista) = doc
            .get_dictionary(pagina)
            .ok()
            .and_then(|p| p.get(b"Annots").ok())
            .and_then(|a| doc.dereference(a).ok())
            .and_then(|(_, a)| a.as_array().ok())
        else {
            continue;
        };
        ids.extend(lista.iter().filter_map(|o| o.as_reference().ok()));
    }
    let (mut ligadas, mut ocultas) = (0, 0);
    for id in ids {
        let Ok(d) = doc.get_dictionary_mut(id) else {
            continue;
        };
        if d.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Popup".as_slice()) {
            continue; // isenta pela norma
        }
        let f = d.get(b"F").and_then(Object::as_i64).unwrap_or(0);
        if f & IMPRIMIR == 0 {
            d.set("F", Object::Integer(f | IMPRIMIR));
            ligadas += 1;
        }
        if f & OCULTA != 0 {
            ocultas += 1;
        }
    }
    if ligadas > 0 {
        m.correcoes.push(format!(
            "{ligadas} link(s)/anotação(ões) marcados para aparecer na impressão"
        ));
    }
    if ocultas > 0 {
        m.avisos.push(format!(
            "{ocultas} anotação(ões) oculta(s): o PDF/A não aceita anotação escondida"
        ));
    }
}

/// Anexos dentro do PDF: o PDF/A-2 só aceita anexo que também seja PDF/A.
fn anexos(doc: &Document) -> Option<String> {
    let mut n = 0usize;
    let arvore = catalogo(doc)
        .ok()
        .and_then(|c| c.get(b"Names").ok())
        .and_then(|o| doc.dereference(o).ok())
        .and_then(|(_, o)| o.as_dict().ok())
        .and_then(|d| d.get(b"EmbeddedFiles").ok())
        .and_then(|o| doc.dereference(o).ok())
        .and_then(|(_, o)| o.as_dict().ok());
    if let Some(a) = arvore {
        n += a
            .get(b"Names")
            .and_then(Object::as_array)
            .map(|l| l.len() / 2)
            .unwrap_or(1)
            .max(1);
    }
    n += doc
        .objects
        .values()
        .filter_map(|o| o.as_dict().ok())
        .filter(|d| {
            d.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"FileAttachment".as_slice())
        })
        .count();
    (n > 0).then(|| {
        format!("{n} anexo(s) dentro do PDF: o PDF/A-2 só aceita anexos que também sejam PDF/A")
    })
}

/// Fontes listadas nos recursos das páginas e as que o texto da página usa de
/// fato (operador `Tf`). Endereços dos dicionários dentro do `doc`.
fn fontes_das_paginas(doc: &Document) -> (HashSet<usize>, HashSet<usize>) {
    let (mut listadas, mut usadas) = (HashSet::new(), HashSet::new());
    for (_, pagina) in doc.get_pages() {
        let Ok(fontes) = doc.get_page_fonts(pagina) else {
            continue;
        };
        if fontes.is_empty() {
            continue;
        }
        let conteudo = doc.get_page_content(pagina);
        let texto = String::from_utf8_lossy(&conteudo);
        let tokens: Vec<&str> = texto.split_ascii_whitespace().collect();
        // fonte "usada" = escolhida com Tf e depois desenhando texto (Tj, TJ, ', ").
        // O reportlab, por exemplo, põe "BT /F1 12 Tf ET" em toda página sem
        // escrever nada, e o veraPDF não reclama disso.
        let mut nomes_usados: HashSet<&[u8]> = HashSet::new();
        let mut atual: Option<&[u8]> = None;
        for (i, t) in tokens.iter().enumerate() {
            match *t {
                "Tf" if i >= 2 => atual = tokens[i - 2].strip_prefix('/').map(str::as_bytes),
                "Tj" | "TJ" | "'" | "\"" => {
                    if let Some(n) = atual {
                        nomes_usados.insert(n);
                    }
                }
                _ => {}
            }
        }
        for (nome, d) in fontes {
            let endereco = std::ptr::from_ref(d) as usize;
            listadas.insert(endereco);
            if nomes_usados.contains(nome.as_slice()) {
                usadas.insert(endereco);
            }
        }
    }
    (listadas, usadas)
}

/// Fontes simples/CID sem programa de fonte incorporado (PDF/A exige incorporar).
/// Fonte que está nos recursos da página mas não desenha nada (comum em PDF de
/// scanner) não conta; a que não está em página nenhuma (ex.: dentro de um
/// formulário) entra, por segurança.
fn fontes_nao_incorporadas(doc: &Document) -> Vec<String> {
    let (listadas, usadas) = fontes_das_paginas(doc);
    let mut nomes = Vec::new();
    for obj in doc.objects.values() {
        let Ok(d) = obj.as_dict() else { continue };
        let endereco = std::ptr::from_ref(d) as usize;
        if listadas.contains(&endereco) && !usadas.contains(&endereco) {
            continue;
        }
        if d.get(b"Type").and_then(Object::as_name).ok() != Some(b"Font".as_slice()) {
            continue;
        }
        let sub = d.get(b"Subtype").and_then(Object::as_name).unwrap_or(b"");
        if matches!(sub, b"Type0" | b"Type3") {
            continue; // Type0 depende da descendente; Type3 tem glifos no próprio PDF
        }
        let incorporada = d
            .get(b"FontDescriptor")
            .ok()
            .and_then(|f| doc.dereference(f).ok())
            .and_then(|(_, f)| f.as_dict().ok())
            .is_some_and(|f| f.has(b"FontFile") || f.has(b"FontFile2") || f.has(b"FontFile3"));
        if !incorporada {
            let nome = d.get(b"BaseFont").and_then(Object::as_name).unwrap_or(b"?");
            let nome = String::from_utf8_lossy(nome).into_owned();
            if !nomes.contains(&nome) {
                nomes.push(nome);
            }
        }
    }
    nomes
        .into_iter()
        .map(|n| format!("fonte não incorporada: {n} (PDF/A exige fontes incorporadas)"))
        .collect()
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn injeta_apos_primeiro_description_e_nao_duplica() {
        let x = r#"<x><rdf:Description rdf:about="" a="1"><dc:title>T</dc:title></rdf:Description></x>"#;
        let y = injetar_pdfaid(x);
        assert!(
            y.starts_with(r#"<x><rdf:Description rdf:about="" a="1"><pdfaid:part"#),
            "{y}"
        );
        assert!(y.contains("<dc:title>T</dc:title>"));
        assert_eq!(injetar_pdfaid(&y), y);
    }

    #[test]
    fn injeta_em_description_autofechada() {
        let y = injetar_pdfaid(r#"<rdf:Description rdf:about=""/>"#);
        assert!(
            y.starts_with(r#"<rdf:Description rdf:about=""><pdfaid:part"#),
            "{y}"
        );
        assert!(y.ends_with("</rdf:Description>"));
    }

    #[test]
    fn remove_pdfaid_elemento_autofechado_e_atributo() {
        let x = format!(
            r#"<rdf:Description pdfaid:part="2" pdfaid:conformance='B' dc:x="1">{}<pdfaid:amd/><dc:title>T</dc:title></rdf:Description>"#,
            marcadores()
        );
        let y = remover_pdfaid(&x);
        assert!(
            !y.contains("pdfaid:part")
                && !y.contains("pdfaid:conformance")
                && !y.contains("pdfaid:amd"),
            "{y}"
        );
        assert_eq!(
            y,
            r#"<rdf:Description dc:x="1"><dc:title>T</dc:title></rdf:Description>"#
        );
    }

    #[test]
    fn datas_pdf_viram_iso8601() {
        assert_eq!(
            data_pdf_para_xmp("D:20231231120000-03'00'").unwrap(),
            "2023-12-31T12:00:00-03:00"
        );
        assert_eq!(
            data_pdf_para_xmp("D:20231231120000Z").unwrap(),
            "2023-12-31T12:00:00Z"
        );
        assert_eq!(data_pdf_para_xmp("D:2023").unwrap(), "2023-01-01T00:00:00");
        assert!(data_pdf_para_xmp("lixo").is_none());
    }

    fn doc_minimo() -> Document {
        let mut doc = Document::with_version("1.7");
        let pages = doc.add_object(Dictionary::from_iter([
            ("Type", Object::Name(b"Pages".to_vec())),
            ("Kids", Object::Array(vec![])),
            ("Count", Object::Integer(0)),
        ]));
        let cat = doc.add_object(Dictionary::from_iter([
            ("Type", Object::Name(b"Catalog".to_vec())),
            ("Pages", Object::Reference(pages)),
        ]));
        doc.trailer.set("Root", Object::Reference(cat));
        let info = doc.add_object(Dictionary::from_iter([
            ("Title", lopdf::text_string("Rescisão & cia")),
            (
                "CreationDate",
                Object::string_literal("D:20240102030405-03'00'"),
            ),
        ]));
        doc.trailer.set("Info", Object::Reference(info));
        doc
    }

    #[test]
    fn aplicar_e_remover_ida_e_volta() {
        let mut doc = doc_minimo();
        assert!(!ja_e_pdfa(&doc));
        let m = aplicar(&mut doc).unwrap();
        assert!(m.avisos.is_empty() && m.correcoes.is_empty(), "{m:?}");
        assert!(ja_e_pdfa(&doc));
        let xmp = ler_xmp(&doc).unwrap();
        assert!(xmp.contains("Rescisão &amp; cia"), "{xmp}");
        assert!(xmp.contains("<xmp:CreateDate>2024-01-02T03:04:05-03:00</xmp:CreateDate>"));
        assert!(doc.trailer.has(b"ID"));
        let meta = doc
            .catalog()
            .unwrap()
            .get(b"Metadata")
            .unwrap()
            .as_reference()
            .unwrap();
        assert!(
            !doc.get_object(meta)
                .unwrap()
                .as_stream()
                .unwrap()
                .dict
                .has(b"Filter")
        );
        assert!(doc.catalog().unwrap().has(b"OutputIntents"));

        remover(&mut doc).unwrap();
        assert!(!ja_e_pdfa(&doc));
        assert!(!doc.catalog().unwrap().has(b"OutputIntents"));
        assert!(
            ler_xmp(&doc).unwrap().contains("Rescisão &amp; cia"),
            "metadados mantidos"
        );
    }

    #[test]
    fn avisa_fonte_nao_incorporada() {
        let mut doc = doc_minimo();
        doc.add_object(Dictionary::from_iter([
            ("Type", Object::Name(b"Font".to_vec())),
            ("Subtype", Object::Name(b"Type1".to_vec())),
            ("BaseFont", Object::Name(b"Helvetica".to_vec())),
        ]));
        let avisos = aplicar(&mut doc).unwrap().avisos;
        assert_eq!(avisos.len(), 1);
        assert!(avisos[0].contains("Helvetica"));
    }
    const XMP_PROPRIO: &str = r#"<?xpacket begin="" id="W5M0MpCehiHzreSzNTczkc9d"?><x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:arq="http://exemplo.com.br/arquivo/1.0/" arq:Caixa="12"><dc:title><rdf:Alt><rdf:li xml:lang="x-default">T</rdf:li></rdf:Alt></dc:title><arq:Setor>Jurídico</arq:Setor><arq:Partes><rdf:Seq><rdf:li>A</rdf:li></rdf:Seq></arq:Partes></rdf:Description></rdf:RDF></x:xmpmeta><?xpacket end="w"?>"#;

    #[test]
    fn descreve_campos_proprios_e_remover_devolve_o_xmp_original() {
        let (novo, prefixos) = descrever_campos_proprios(XMP_PROPRIO).unwrap();
        assert_eq!(prefixos, ["arq"]);
        for trecho in [
            "<pdfaSchema:namespaceURI>http://exemplo.com.br/arquivo/1.0/</pdfaSchema:namespaceURI>",
            "<pdfaProperty:name>Caixa</pdfaProperty:name><pdfaProperty:valueType>Text<",
            "<pdfaProperty:name>Setor</pdfaProperty:name><pdfaProperty:valueType>Text<",
            "<pdfaProperty:name>Partes</pdfaProperty:name><pdfaProperty:valueType>seq Text<",
        ] {
            assert!(novo.contains(trecho), "falta {trecho}\n{novo}");
        }
        assert!(
            !novo.contains("<pdfaProperty:name>title<"),
            "dc é conhecido"
        );
        assert!(
            novo.contains("<arq:Setor>Jurídico</arq:Setor>"),
            "campo intacto"
        );
        assert_eq!(remover_descricao(&novo), XMP_PROPRIO);
        // já descrito ou sem campo próprio: não mexe
        assert!(descrever_campos_proprios(&novo).is_none());
        assert!(descrever_campos_proprios(&pacote_xmp("")).is_none());
    }

    #[test]
    fn mantem_perfil_de_cor_existente_e_corrige_links() {
        let mut doc = doc_minimo();
        let outro = Dictionary::from_iter([
            ("Type", Object::Name(b"OutputIntent".to_vec())),
            ("S", Object::Name(b"GTS_PDFX".to_vec())),
            (
                "OutputConditionIdentifier",
                Object::string_literal("FOGRA39"),
            ),
        ]);
        let link = doc.add_object(Dictionary::from_iter([
            ("Type", Object::Name(b"Annot".to_vec())),
            ("Subtype", Object::Name(b"Link".to_vec())),
        ]));
        let oculta = doc.add_object(Dictionary::from_iter([
            ("Type", Object::Name(b"Annot".to_vec())),
            ("Subtype", Object::Name(b"Text".to_vec())),
            ("F", Object::Integer(2 | 4)),
        ]));
        let pages = doc
            .catalog()
            .unwrap()
            .get(b"Pages")
            .unwrap()
            .as_reference()
            .unwrap();
        let pagina = doc.add_object(Dictionary::from_iter([
            ("Type", Object::Name(b"Page".to_vec())),
            ("Parent", Object::Reference(pages)),
            (
                "Annots",
                Object::Array(vec![Object::Reference(link), Object::Reference(oculta)]),
            ),
        ]));
        let p = doc.get_dictionary_mut(pages).unwrap();
        p.set("Kids", Object::Array(vec![Object::Reference(pagina)]));
        p.set("Count", Object::Integer(1));
        doc.catalog_mut().unwrap().set(
            "OutputIntents",
            Object::Array(vec![Object::Dictionary(outro)]),
        );

        let m = aplicar(&mut doc).unwrap();
        let lista = doc
            .catalog()
            .unwrap()
            .get(b"OutputIntents")
            .unwrap()
            .as_array()
            .unwrap()
            .clone();
        assert_eq!(lista.len(), 2, "o perfil antigo fica");
        assert_eq!(
            lista[0]
                .as_dict()
                .unwrap()
                .get(b"S")
                .unwrap()
                .as_name()
                .unwrap(),
            b"GTS_PDFX"
        );
        assert_eq!(
            doc.get_dictionary(link)
                .unwrap()
                .get(b"F")
                .unwrap()
                .as_i64()
                .unwrap(),
            4
        );
        assert!(m.correcoes.iter().any(|c| c.starts_with("1 link")), "{m:?}");
        assert!(m.avisos.iter().any(|a| a.contains("oculta")), "{m:?}");

        remover(&mut doc).unwrap();
        let lista = doc
            .catalog()
            .unwrap()
            .get(b"OutputIntents")
            .unwrap()
            .as_array()
            .unwrap()
            .clone();
        assert_eq!(lista.len(), 1, "remover tira só o nosso");
    }

    #[test]
    fn avisa_anexo() {
        let mut doc = doc_minimo();
        let names = Dictionary::from_iter([(
            "EmbeddedFiles",
            Object::Dictionary(Dictionary::from_iter([(
                "Names",
                Object::Array(vec![Object::string_literal("a.txt"), Object::Null]),
            )])),
        )]);
        doc.catalog_mut()
            .unwrap()
            .set("Names", Object::Dictionary(names));
        let avisos = aplicar(&mut doc).unwrap().avisos;
        assert!(
            avisos.iter().any(|a| a.starts_with("1 anexo")),
            "{avisos:?}"
        );
    }

    #[test]
    fn reaproveita_perfil_rgb_existente_e_ignora_fonte_sem_uso() {
        let mut doc = doc_minimo();
        let icc = doc.add_object(Stream::new(
            Dictionary::from_iter([("N", Object::Integer(3))]),
            PERFIL_SRGB.to_vec(),
        ));
        let outro = Dictionary::from_iter([
            ("Type", Object::Name(b"OutputIntent".to_vec())),
            ("S", Object::Name(b"GTS_PDFX".to_vec())),
            ("DestOutputProfile", Object::Reference(icc)),
        ]);
        doc.catalog_mut().unwrap().set(
            "OutputIntents",
            Object::Array(vec![Object::Dictionary(outro)]),
        );
        // página com uma fonte nos recursos que o conteúdo não usa
        let fonte = doc.add_object(Dictionary::from_iter([
            ("Type", Object::Name(b"Font".to_vec())),
            ("Subtype", Object::Name(b"Type1".to_vec())),
            ("BaseFont", Object::Name(b"Helvetica".to_vec())),
        ]));
        let conteudo = doc.add_object(Stream::new(
            Dictionary::new(),
            b"q 10 0 0 10 0 0 cm Q".to_vec(),
        ));
        let pages = doc
            .catalog()
            .unwrap()
            .get(b"Pages")
            .unwrap()
            .as_reference()
            .unwrap();
        let pagina = doc.add_object(Dictionary::from_iter([
            ("Type", Object::Name(b"Page".to_vec())),
            ("Parent", Object::Reference(pages)),
            ("Contents", Object::Reference(conteudo)),
            (
                "Resources",
                Object::Dictionary(Dictionary::from_iter([(
                    "Font",
                    Object::Dictionary(Dictionary::from_iter([("F1", Object::Reference(fonte))])),
                )])),
            ),
        ]));
        let p = doc.get_dictionary_mut(pages).unwrap();
        p.set("Kids", Object::Array(vec![Object::Reference(pagina)]));
        p.set("Count", Object::Integer(1));

        let m = aplicar(&mut doc).unwrap();
        assert!(m.avisos.is_empty(), "{m:?}");
        assert!(m.correcoes.iter().any(|c| c.contains("perfil")), "{m:?}");
        let lista = doc
            .catalog()
            .unwrap()
            .get(b"OutputIntents")
            .unwrap()
            .as_array()
            .unwrap()
            .clone();
        let perfil = |o: &Object| {
            o.as_dict()
                .unwrap()
                .get(b"DestOutputProfile")
                .unwrap()
                .as_reference()
                .unwrap()
        };
        assert_eq!(
            perfil(&lista[0]),
            perfil(&lista[1]),
            "mesmo objeto de perfil"
        );

        // agora o conteúdo usa a fonte: vira aviso
        if let Ok(Object::Stream(s)) = doc.get_object_mut(conteudo) {
            s.set_plain_content(b"BT /F1 12 Tf ET".to_vec());
        }
        assert!(
            fontes_nao_incorporadas(&doc).is_empty(),
            "Tf sem texto não conta"
        );
        if let Ok(Object::Stream(s)) = doc.get_object_mut(conteudo) {
            s.set_plain_content(b"BT /F1 12 Tf (x) Tj ET".to_vec());
        }
        assert!(fontes_nao_incorporadas(&doc)[0].contains("Helvetica"));
    }
}
