import subprocess, sys, os, json
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from impressao import impressao, achatar
from pypdf import PdfReader
CLI = '/home/user/ocr-pdfa/target/release/ocr-pdfa-cli'
MODOS = {
  'leve': ['--modo', 'leve'], 'normal': ['--modo', 'normal'], 'maximo': ['--modo', 'maximo'],
  'normal_pdf_comum': ['--modo', 'normal', '--pdf'],
  'somente_pdfa': None, 'remover_pdfa': None,
}
os.makedirs('saida', exist_ok=True)
rel = {}
for arq in ['a_info_sem_xmp.pdf', 'b_info_com_xmp.pdf', 'c_completo.pdf', 'd_ja_pdfa.pdf']:
    antes = achatar(impressao(arq))
    for modo, op in MODOS.items():
        out = f'saida/{arq[:-4]}__{modo}.pdf'
        if modo == 'somente_pdfa': cmd = [CLI, '--somente-pdfa', arq, out]
        elif modo == 'remover_pdfa': cmd = [CLI, '--remover-pdfa', arq, out]
        else: cmd = [CLI, arq, out] + op
        p = subprocess.run(cmd, capture_output=True, text=True)
        if p.returncode != 0:
            rel[(arq, modo)] = {'ERRO': p.stdout[-400:] + p.stderr[-400:]}; continue
        depois = achatar(impressao(out))
        dif = {}
        for k in sorted(set(antes) | set(depois)):
            if antes.get(k) != depois.get(k):
                dif[k] = [antes.get(k), depois.get(k)]
        r = PdfReader(out)
        txt = ' '.join((pg.extract_text() or '') for pg in r.pages)
        dif['_texto_ocr'] = txt[:60].replace('\n', ' ')
        rel[(arq, modo)] = dif
for (a, m), d in rel.items():
    print(f'=== {a} / {m}')
    for k, v in d.items(): print('  ', k, ':', v)
