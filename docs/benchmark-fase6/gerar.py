# gera páginas sintéticas difíceis com texto de referência
import random, textwrap, sys
from PIL import Image, ImageDraw, ImageFont, ImageFilter
import numpy as np, cv2
random.seed(7); np.random.seed(7)
CORPUS = open(sys.argv[1], encoding='utf-8').read().split('\n\n')
F = '/usr/share/fonts/truetype/'
FONTES = {'serif': F+'liberation/LiberationSerif-Regular.ttf', 'sans': F+'liberation/LiberationSans-Regular.ttf',
          'mono': F+'liberation/LiberationMono-Regular.ttf', 'dserif': F+'dejavu/DejaVuSerif.ttf'}
W, H = 1700, 2200  # ~200 dpi carta

def pagina(fonte, pt, k):
    f = ImageFont.truetype(FONTES[fonte], pt)
    img = Image.new('L', (W, H), 255); d = ImageDraw.Draw(img)
    y = 120; linhas = []
    paras = CORPUS[k % len(CORPUS):] + CORPUS
    largura = int(1450 / (pt * (0.6 if fonte == 'mono' else 0.48)))
    for p in paras:
        for l in textwrap.wrap(p.replace('\n', ' '), largura):
            if y + pt * 1.5 > H - 120: return img, linhas
            d.text((130, y), l, font=f, fill=0); linhas.append(l); y += int(pt * 1.45)
        y += int(pt * 0.8)
    return img, linhas

def ruido(a, s): return np.clip(a + np.random.normal(0, s, a.shape), 0, 255)
def jpeg(a, q):
    ok, b = cv2.imencode('.jpg', a.astype(np.uint8), [cv2.IMWRITE_JPEG_QUALITY, q]); return cv2.imdecode(b, 0).astype(float)
def girar(a, g):
    M = cv2.getRotationMatrix2D((W/2, H/2), g, 1); return cv2.warpAffine(a, M, (W, H), borderValue=255)
def baixar(a, f):
    s = cv2.resize(a, (int(W*f), int(H*f)), interpolation=cv2.INTER_AREA); return cv2.resize(s, (W, H), interpolation=cv2.INTER_LINEAR)
def carimbo(a):
    img = Image.fromarray(a.astype(np.uint8)); d = ImageDraw.Draw(img)
    for cx, cy in [(1150, 600), (500, 1500)]:
        d.ellipse((cx-230, cy-230, cx+230, cy+230), outline=110, width=10)
        d.text((cx-170, cy-30), 'RECEBIDO 12/03', font=ImageFont.truetype(FONTES['sans'], 48), fill=110)
    return np.array(img).astype(float)
def tinta_falha(a):
    m = (np.random.rand(*a.shape) < 0.25); a = a.copy(); a[(a < 128) & m] = 200; return a

CASOS = [
 ('01_limpo', 'serif', 30, lambda a: a),
 ('02_desfocado_ruido', 'serif', 28, lambda a: ruido(cv2.GaussianBlur(a, (0, 0), 1.6), 25)),
 ('03_torto_3graus', 'sans', 28, lambda a: ruido(girar(a, 3.0), 10)),
 ('04_fundo_cinza_jpeg', 'dserif', 28, lambda a: jpeg(np.clip(a*0.55 + 95 + np.random.normal(0, 18, a.shape), 0, 255), 25)),
 ('05_fonte_pequena_100dpi', 'serif', 20, lambda a: baixar(a, 0.5)),
 ('06_carimbo', 'sans', 28, lambda a: ruido(carimbo(a), 12)),
 ('07_maquina_tinta_falha', 'mono', 28, lambda a: cv2.GaussianBlur(tinta_falha(a), (0, 0), 1.0)),
 ('08_xerox_ruim', 'serif', 26, lambda a: jpeg(ruido(baixar(cv2.GaussianBlur(girar(a, -1.2), (0, 0), 1.2), 0.6), 30), 30)),
]
for k, (nome, fonte, pt, deg) in enumerate(CASOS):
    img, linhas = pagina(fonte, pt, k * 2)
    a = deg(np.array(img).astype(float))
    cv2.imwrite(f'{sys.argv[2]}/{nome}.png', a.astype(np.uint8))
    open(f'{sys.argv[2]}/{nome}.gt.txt', 'w', encoding='utf-8').write('\n'.join(linhas) + '\n')
    print(nome, len(linhas), 'linhas')
