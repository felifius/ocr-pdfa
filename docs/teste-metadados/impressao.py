# Tira a "impressão digital" de metadados e estrutura de um PDF e compara duas.
import sys, json, hashlib, re
import xml.etree.ElementTree as ET
from pypdf import PdfReader

RDF = '{http://www.w3.org/1999/02/22-rdf-syntax-ns#}'
PDFAID = '{http://www.aiim.org/pdfa/ns/id/}'

def xmp_props(r):
    m = r.trailer['/Root'].get('/Metadata')
    if m is None: return None
    raw = m.get_object().get_data().decode('utf-8', 'replace')
    raw = re.sub(r'<\?xpacket[^>]*\?>', '', raw).strip()
    root = ET.fromstring(raw)
    out = {}
    for desc in root.iter(RDF + 'Description'):
        for k, v in desc.attrib.items():
            if not k.startswith(RDF): out[k] = v
        for el in desc:
            lis = [li.text or '' for li in el.iter(RDF + 'li')]
            out[el.tag] = ' | '.join(lis) if lis else (el.text or '').strip()
    return out

def outline(r, itens=None):
    res = []
    for it in (r.outline if itens is None else itens):
        if isinstance(it, list): res.append(outline(r, it))
        else: res.append([it.title, r.get_destination_page_number(it)])
    return res

def impressao(caminho):
    r = PdfReader(caminho)
    root = r.trailer['/Root']
    info = {k: str(v) for k, v in (r.metadata or {}).items()}
    paginas = []
    for p in r.pages:
        imgs = []
        res = p.get('/Resources', {})
        xo = res.get('/XObject', {}) if res else {}
        for n in sorted(xo or {}):
            o = xo[n].get_object()
            if o.get('/Subtype') == '/Image':
                imgs.append(hashlib.sha256(o._data).hexdigest()[:16])
        anots = []
        for a in p.get('/Annots', []) or []:
            a = a.get_object()
            uri = a.get('/A', {}).get('/URI') if a.get('/A') else None
            anots.append([str(a.get('/Subtype')), str(uri) if uri else None, [round(float(x), 2) for x in a.get('/Rect')]])
        paginas.append({
            'MediaBox': [round(float(x), 2) for x in p.mediabox],
            'CropBox': [round(float(x), 2) for x in p.cropbox],
            'Rotate': p.rotation,
            'imagens': imgs,
            'anotacoes': anots,
            'texto_original_presente': None,
        })
    anexos = {n: hashlib.sha256(b''.join(v)).hexdigest()[:16] for n, v in r.attachments.items()}
    vp = root.get('/ViewerPreferences')
    return {
        'Info': info,
        'XMP': xmp_props(r),
        'Catalogo': {
            'Lang': str(root.get('/Lang')) if root.get('/Lang') else None,
            'PageMode': str(root.get('/PageMode')) if root.get('/PageMode') else None,
            'ViewerPreferences': {k: str(v) for k, v in vp.get_object().items()} if vp else None,
            'PageLabels': r.page_labels,
            'Marcadores': outline(r),
            'Anexos': anexos,
            'OutputIntents': len(root.get('/OutputIntents') or []),
        },
        'Paginas': paginas,
        'Trailer_ID': r.trailer.get('/ID') is not None,
        'Versao_PDF': r.pdf_header,
    }

def achatar(d, pre=''):
    if isinstance(d, dict):
        out = {}
        for k, v in d.items(): out.update(achatar(v, f'{pre}{k}/'))
        if not d: out[pre.rstrip('/')] = '{}'
        return out
    return {pre.rstrip('/'): json.dumps(d, ensure_ascii=False)}

if __name__ == '__main__':
    print(json.dumps(impressao(sys.argv[1]), ensure_ascii=False, indent=1))
