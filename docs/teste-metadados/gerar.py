# Gera PDFs de teste com metadados variados.
import io, sys
from reportlab.pdfgen import canvas
from reportlab.lib.pagesizes import A4
from PIL import Image
from pypdf import PdfReader, PdfWriter
from pypdf.generic import NameObject, TextStringObject, DictionaryObject, ArrayObject, NumberObject, DecodedStreamObject, create_string_object

# uso: python gerar.py <imagem_de_pagina.png>
IMG = Image.open(sys.argv[1]).convert('L')

def scan_page(c, rot_note=''):
    w, h = A4
    buf = io.BytesIO(); IMG.save(buf, 'PNG'); buf.seek(0)
    from reportlab.lib.utils import ImageReader
    c.drawImage(ImageReader(buf), 0, 0, w, h)
    c.showPage()

def base(path, paginas):
    c = canvas.Canvas(path, pagesize=A4, invariant=1)
    for p in paginas:
        if p == 'scan':
            scan_page(c)
        else:
            c.setFont('Helvetica', 14); c.drawString(72, 750, 'Pagina com texto digital: indice do contrato'); c.showPage()
    c.save()

INFO = {
    '/Title': 'Contrato de prestação de serviços — São Paulo',
    '/Author': 'José Ângelo Conceição',
    '/Subject': 'Teste de metadados (acentuação ç ã é)',
    '/Keywords': 'contrato; OCR; PDF/A; teste',
    '/Creator': 'Gerador de teste 1.0',
    '/Producer': 'reportlab + pypdf',
    '/CreationDate': "D:20230415093012-03'00'",
    '/ModDate': "D:20240102101500-03'00'",
    '/NumeroProcesso': '0001234-56.2024.8.26.0100',
}

XMP = '''<?xpacket begin="﻿" id="W5M0MpCehiHzreSzNTczkc9d"?>
<x:xmpmeta xmlns:x="adobe:ns:meta/">
<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
<rdf:Description rdf:about="" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmlns:pdf="http://ns.adobe.com/pdf/1.3/" xmlns:xmpMM="http://ns.adobe.com/xap/1.0/mm/" xmlns:empresa="http://exemplo.com.br/ns/empresa/1.0/">
<dc:title><rdf:Alt><rdf:li xml:lang="x-default">Contrato de prestação de serviços — São Paulo</rdf:li></rdf:Alt></dc:title>
<dc:creator><rdf:Seq><rdf:li>José Ângelo Conceição</rdf:li></rdf:Seq></dc:creator>
<dc:description><rdf:Alt><rdf:li xml:lang="x-default">Teste de metadados (acentuação ç ã é)</rdf:li></rdf:Alt></dc:description>
<pdf:Keywords>contrato; OCR; PDF/A; teste</pdf:Keywords>
<pdf:Producer>reportlab + pypdf</pdf:Producer>
<xmp:CreatorTool>Gerador de teste 1.0</xmp:CreatorTool>
<xmp:CreateDate>2023-04-15T09:30:12-03:00</xmp:CreateDate>
<xmp:ModifyDate>2024-01-02T10:15:00-03:00</xmp:ModifyDate>
<xmpMM:DocumentID>uuid:11111111-2222-3333-4444-555555555555</xmpMM:DocumentID>
<empresa:Setor>Jurídico</empresa:Setor>
<empresa:Caixa>CX-0042</empresa:Caixa>
</rdf:Description>
</rdf:RDF>
</x:xmpmeta>
<?xpacket end="w"?>'''

def com_meta(src, dst, xmp=None, extras=False, pdfa=False):
    r = PdfReader(src); w = PdfWriter(clone_from=r)
    w.add_metadata(INFO)
    if xmp:
        x = xmp
        if pdfa:
            x = x.replace('<empresa:Setor>', '<pdfaid:part xmlns:pdfaid="http://www.aiim.org/pdfa/ns/id/">2</pdfaid:part><pdfaid:conformance xmlns:pdfaid="http://www.aiim.org/pdfa/ns/id/">B</pdfaid:conformance>\n<empresa:Setor>')
        s = DecodedStreamObject(); s.set_data(x.encode('utf-8'))
        s.update({NameObject('/Type'): NameObject('/Metadata'), NameObject('/Subtype'): NameObject('/XML')})
        w._root_object[NameObject('/Metadata')] = w._add_object(s)
    if extras:
        root = w._root_object
        root[NameObject('/Lang')] = TextStringObject('pt-BR')
        root[NameObject('/PageMode')] = NameObject('/UseOutlines')
        root[NameObject('/ViewerPreferences')] = DictionaryObject({NameObject('/DisplayDocTitle'): __import__('pypdf').generic.BooleanObject(True)})
        w.add_outline_item('Capítulo 1 — Índice', 0)
        cap2 = w.add_outline_item('Capítulo 2 — Cláusulas', 1)
        w.add_outline_item('2.1 Pagamento', 1, parent=cap2)
        w.set_page_label(0, 0, style='/r')
        w.set_page_label(1, len(w.pages)-1, style='/D', prefix='A-')
        w.add_attachment('anexo.txt', 'conteúdo do anexo'.encode('utf-8'))
        from pypdf.annotations import Link
        w.add_annotation(0, Link(rect=(72, 700, 300, 720), url='https://exemplo.com.br/contrato'))
        w.pages[len(w.pages)-1][NameObject('/Rotate')] = NumberObject(90)
        w.pages[1].mediabox.lower_left = (10, 10)
    with open(dst, 'wb') as f: w.write(f)

base('_scan.pdf', ['scan'])
base('_misto.pdf', ['texto', 'scan', 'scan'])
com_meta('_scan.pdf', 'a_info_sem_xmp.pdf')
com_meta('_scan.pdf', 'b_info_com_xmp.pdf', xmp=XMP)
com_meta('_misto.pdf', 'c_completo.pdf', xmp=XMP, extras=True)
com_meta('_misto.pdf', 'd_ja_pdfa.pdf', xmp=XMP, extras=True, pdfa=True)
print('ok')
