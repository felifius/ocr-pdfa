import sys, numpy as np, cv2
sys.argv=['x','corpus.txt','ext']
src=open('gerar.py').read().split('CASOS = [')[0]
exec(src)
CASOS=[('e1_ruido60','serif',26,lambda a: ruido(cv2.GaussianBlur(a,(0,0),1.5),60)),
 ('e2_blur3','serif',26,lambda a: cv2.GaussianBlur(a,(0,0),3.0)),
 ('e3_75dpi','serif',22,lambda a: baixar(a,0.37)),
 ('e4_jpeg5_cinza','sans',24,lambda a: jpeg(np.clip(a*0.4+120+np.random.normal(0,25,a.shape),0,255),5)),
 ('e5_tinta50','mono',26,lambda a: cv2.GaussianBlur(tinta_falha(tinta_falha(a)),(0,0),1.4)),
 ('e6_tudo','serif',24,lambda a: jpeg(ruido(baixar(cv2.GaussianBlur(girar(a,2),(0,0),2.0),0.45),45),15))]
import os; os.makedirs('ext',exist_ok=True)
for k,(nome,fonte,pt,deg) in enumerate(CASOS):
    img,linhas=pagina(fonte,pt,k*3)
    a=deg(np.array(img).astype(float)); cv2.imwrite(f'ext/{nome}.pgm',a.astype(np.uint8))
    open(f'ext/{nome}.gt.txt','w',encoding='utf-8').write('\n'.join(linhas)+'\n')
