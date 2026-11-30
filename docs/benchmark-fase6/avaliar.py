import sys, glob, os, time, subprocess, re
import numpy as np
from rapidocr import RapidOCR
def norm(s): return re.sub(r'\s+', ' ', s).strip()
def lev(a, b):
    prev = list(range(len(b)+1))
    for i, ca in enumerate(a, 1):
        cur = [i]
        for j, cb in enumerate(b, 1):
            cur.append(min(prev[j]+1, cur[j-1]+1, prev[j-1]+(ca != cb)))
        prev = cur
    return prev[-1]
def cer(ref, hyp): ref, hyp = norm(ref), norm(hyp); return lev(ref, hyp)/len(ref)
def wer(ref, hyp):
    r, h = norm(ref).split(), norm(hyp).split(); return lev(r, h)/len(r)
def tess(img, d):
    return subprocess.run(['tesseract', img, '-', '--tessdata-dir', d, '-l', 'por', '--oem', '1', '--psm', '3'],
        capture_output=True, text=True, env={**os.environ, 'OMP_THREAD_LIMIT': '1'}).stdout
OX = '/tmp/claude-0/dl/pp/ox/onnxocr/models/ppocrv6/'
def paddle(tam):
    params = {'Global.log_level': 'error', 'EngineConfig.onnxruntime.intra_op_num_threads': 1,
              'Global.use_cls': False,
              'Det.model_path': OX+f'{tam}/det/det.onnx', 'Rec.model_path': OX+f'{tam}/rec/rec.onnx',
              'Rec.rec_keys_path': OX+('ppocrv6_dict.txt' if tam=='small' else 'ppocrv6_tiny_dict.txt')}
    eng = RapidOCR(params=params)
    def f(img):
        r = eng(img)
        return '\n'.join(r.txts) if r.txts else ''
    return f
motores = {'tess_best': lambda i: tess(i, '/tmp/claude-0/b6/td'), 'tess_fast': lambda i: tess(i, '/tmp/claude-0/b6/tdf'),
           'pp6_small': paddle('small'), 'pp6_tiny': paddle('tiny')}
sel = sys.argv[2].split(',') if len(sys.argv) > 2 else list(motores)
tot = {m: [0, 0, 0] for m in sel}
print(f"{'página':28}" + ''.join(f'{m:>22}' for m in sel))
for img in sorted(glob.glob(sys.argv[1] + '/*.png')):
    ref = open(img[:-4] + '.gt.txt', encoding='utf-8').read()
    row = f'{os.path.basename(img)[:-4]:28}'
    for m in sel:
        t = time.time(); hyp = motores[m](img); dt = time.time() - t
        os.makedirs(f'saida/{m}', exist_ok=True)
        open(f'saida/{m}/{os.path.basename(img)[:-4]}.txt', 'w').write(hyp)
        c, w = cer(ref, hyp), wer(ref, hyp); tot[m][0] += c; tot[m][1] += w; tot[m][2] += dt
        row += f'   {c*100:5.1f}% {w*100:5.1f}% {dt:4.1f}s'
    print(row, flush=True)
n = len(glob.glob(sys.argv[1] + '/*.png'))
print(f"{'MÉDIA (CER WER s/pág)':28}" + ''.join(f'   {v[0]/n*100:5.1f}% {v[1]/n*100:5.1f}% {v[2]/n:4.1f}s' for v in tot.values()))
