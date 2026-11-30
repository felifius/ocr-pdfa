import sys, glob, os, re
def norm(s): return re.sub(r'\s+', ' ', s).strip()
def lev(a, b):
    prev = list(range(len(b)+1))
    for i, ca in enumerate(a, 1):
        cur = [i]
        for j, cb in enumerate(b, 1):
            cur.append(min(prev[j]+1, cur[j-1]+1, prev[j-1]+(ca != cb)))
        prev = cur
    return prev[-1]
motores = sys.argv[2:]
print(f"{'página':26}" + ''.join(f'{m:>18}' for m in motores))
tot = {m: [0, 0] for m in motores}; n = 0
for gt in sorted(glob.glob(sys.argv[1] + '/*.gt.txt')):
    nome = os.path.basename(gt)[:-7]; ref = norm(open(gt, encoding='utf-8').read()); n += 1
    row = f'{nome:26}'
    for m in motores:
        hyp = norm(open(f'saida/{m}/{nome}.txt', encoding='utf-8').read())
        c = lev(ref, hyp) / len(ref); w = lev(ref.split(), hyp.split()) / len(ref.split())
        tot[m][0] += c; tot[m][1] += w; row += f'   {c*100:5.1f}% {w*100:5.1f}%'
    print(row)
print(f"{'MÉDIA (CER WER)':26}" + ''.join(f'   {v[0]/n*100:5.1f}% {v[1]/n*100:5.1f}%' for v in tot.values()))
