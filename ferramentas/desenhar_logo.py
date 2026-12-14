# desenha o símbolo GRM (folhas + barra vermelha) a partir da geometria medida na imagem
import sys
from PIL import Image, ImageDraw
PRETO=(0x22,0x22,0x22,255); VERM=(0xB2,0x27,0x3A,255)
# geometria original (px da imagem enviada), origem arbitrária
RET=[(1422,91,1499,95),(1495,91,1499,183),   # folha de trás
     (1409,103,1486,107),(1482,103,1486,195),# folha da frente
     (1422,124,1470,128),(1422,140,1470,144),(1422,155,1470,159)]
BARRA=(1531,70,1537,216)
def icone(tam, fundo=True):
    S=8; T=tam*S
    im=Image.new('RGBA',(T,T),(0,0,0,0)); d=ImageDraw.Draw(im)
    if fundo:
        d.rounded_rectangle((0,0,T-1,T-1), radius=int(T*0.18), fill=(255,255,255,255), outline=(0xD0,0xD4,0xDA,255), width=max(S,int(T*0.012)))
    x0,x1=1409,1537; y0,y1=70,216
    w,h=x1-x0+1,y1-y0+1
    esc=T*0.70/max(w,h)
    ox=(T-w*esc)/2-x0*esc; oy=(T-h*esc)/2-y0*esc
    for (a,b,c,e) in RET:
        d.rectangle((a*esc+ox,b*esc+oy,(c+1)*esc+ox,(e+1)*esc+oy),fill=PRETO)
    a,b,c,e=BARRA
    d.rectangle((a*esc+ox,b*esc+oy,(c+1)*esc+ox,(e+1)*esc+oy),fill=VERM)
    return im.resize((tam,tam),Image.LANCZOS)
out=sys.argv[1]
icone(256).save(out+'/logo-256.png')
icone(256).save(out+'/grm.ico', sizes=[(16,16),(24,24),(32,32),(48,48),(64,64),(128,128),(256,256)])
i64=icone(64); open(out+'/icone-64.rgba','wb').write(i64.tobytes())
