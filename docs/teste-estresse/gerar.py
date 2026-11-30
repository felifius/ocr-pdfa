# gera N PDFs pequenos (texto, sem OCR necessário) em várias subpastas
import os, sys, random, zlib
dest, n, pastas = sys.argv[1], int(sys.argv[2]), int(sys.argv[3])
img_frac = float(sys.argv[4]) if len(sys.argv) > 4 else 0.0
random.seed(1)
def pdf(paginas, imagem):
    objs = []
    kids = []
    font_id = 3
    objs.append(None); objs.append(None)  # 1 catalog, 2 pages
    objs.append(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>")
    for p in range(paginas):
        if imagem:
            w, h = 850, 1100
            raw = bytearray(b"\xff" * (w * h))
            for y in range(100, 1000, 40):
                for x in range(100, 750):
                    if (x // 7 + y // 40) % 3: raw[y * w + x] = 0; raw[(y+1)*w+x] = 0
            data = zlib.compress(bytes(raw))
            objs.append(b"<< /Type /XObject /Subtype /Image /Width %d /Height %d /ColorSpace /DeviceGray /BitsPerComponent 8 /Filter /FlateDecode /Length %d >>\nstream\n" % (w, h, len(data)) + data + b"\nendstream")
            img = len(objs)
            c = b"q 612 0 0 792 0 0 cm /Im0 Do Q"
            res = b"<< /XObject << /Im0 %d 0 R >> >>" % img
        else:
            linhas = b"".join(b"BT /F1 11 Tf 50 %d Td (Linha %d da pagina %d, texto de teste do lote grande.) Tj ET\n" % (750 - i * 14, i, p + 1) for i in range(50))
            c = linhas
            res = b"<< /Font << /F1 3 0 R >> >>"
        objs.append(b"<< /Length %d >>\nstream\n" % len(c) + c + b"\nendstream")
        cid = len(objs)
        objs.append(b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources %s /Contents %d 0 R >>" % (res, cid))
        kids.append(len(objs))
    objs[0] = b"<< /Type /Catalog /Pages 2 0 R >>"
    objs[1] = b"<< /Type /Pages /Kids [%s] /Count %d >>" % (b" ".join(b"%d 0 R" % k for k in kids), len(kids))
    out = bytearray(b"%PDF-1.4\n")
    offs = []
    for i, o in enumerate(objs):
        offs.append(len(out))
        out += b"%d 0 obj\n" % (i + 1) + o + b"\nendobj\n"
    x = len(out)
    out += b"xref\n0 %d\n0000000000 65535 f \n" % (len(objs) + 1)
    for o in offs: out += b"%010d 00000 n \n" % o
    out += b"trailer\n<< /Size %d /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF\n" % (len(objs) + 1, x)
    return bytes(out)
for i in range(n):
    sub = os.path.join(dest, "Lote %03d" % (i % pastas), "sub %d" % (i % 3))
    os.makedirs(sub, exist_ok=True)
    imagem = random.random() < img_frac
    with open(os.path.join(sub, "documento_%05d_%s.pdf" % (i, "scan" if imagem else "texto")), "wb") as f:
        f.write(pdf(random.randint(1, 4) if not imagem else 1, imagem))
