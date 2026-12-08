# Minimal standard DEX 035 assembler for three Java methods. All refs sorted by DEX specification.
import struct, hashlib, zlib
from pathlib import Path
U=lambda x:struct.pack('<I',x)
H=lambda x:struct.pack('<H',x&65535)
def ul(x):
 b=bytearray()
 while x>=128:b.append((x&127)|128);x>>=7
 b.append(x);return b
C='Lcom/oxide/oxideflashback/AdminActivity;'; P='Lcom/unity3d/player/UnityPlayerActivity;'; I='Landroid/view/View$OnClickListener;'; V='V'; INT='I'; B='Z'; S='Ljava/lang/String;'; CS='Ljava/lang/CharSequence;'; CT='Landroid/content/Context;'; VIEW='Landroid/view/View;'; BUNDLE='Landroid/os/Bundle;'; BTN='Landroid/widget/Button;'; LP='Landroid/widget/FrameLayout$LayoutParams;'; VLP='Landroid/view/ViewGroup$LayoutParams;'; WV='Landroid/webkit/WebView;'; WS='Landroid/webkit/WebSettings;'; WC='Landroid/webkit/WebViewClient;'; BUILDER='Landroid/app/AlertDialog$Builder;'; AD='Landroid/app/AlertDialog;'; DIALOG='Landroid/content/DialogInterface$OnClickListener;'; WIN='Landroid/view/Window;'; ACT='Landroid/app/Activity;'
refs=set(); strings=set(); types=set(); protos=set()
def m(c,n,r,*p):
 k=(c,n,r,p);refs.add(k);types.update((c,r,*p));strings.add(n);protos.add((r,p));return k
ctor=m(C,'<init>',V);create=m(C,'onCreate',V,BUNDLE);click=m(C,'onClick',V,VIEW);types.add(I)
baseinit=m(P,'<init>',V);basecreate=m(P,'onCreate',V,BUNDLE)
binit=m(BTN,'<init>',V,CT);btext=m('Landroid/widget/TextView;','setText',V,CS);blistener=m(VIEW,'setOnClickListener',V,I);balpha=m(VIEW,'setAlpha',V,'F');lpinit=m(LP,'<init>',V,INT,INT,INT);margins=m('Landroid/view/ViewGroup$MarginLayoutParams;','setMargins',V,INT,INT,INT,INT);add=m(ACT,'addContentView',V,VIEW,VLP)
winit=m(WV,'<init>',V,CT);getsettings=m(WV,'getSettings',WS);js=m(WS,'setJavaScriptEnabled',V,B);fileaccess=m(WS,'setAllowFileAccess',V,B);contentaccess=m(WS,'setAllowContentAccess',V,B);wcinit=m(WC,'<init>',V);setwclient=m(WV,'setWebViewClient',V,WC);load=m(WV,'loadUrl',V,S); CH='Landroid/webkit/WebChromeClient;'; chinit=m(CH,'<init>',V); setch=m(WV,'setWebChromeClient',V,CH)
dinit=m(BUILDER,'<init>',V,CT);title=m(BUILDER,'setTitle',BUILDER,CS);setview=m(BUILDER,'setView',BUILDER,VIEW);neg=m(BUILDER,'setNegativeButton',BUILDER,CS,DIALOG);show=m(BUILDER,'show',AD);window=m('Landroid/app/Dialog;','getWindow',WIN);layout=m(WIN,'setLayout',V,INT,INT)
for x in ['ADMIN','REVOKED ADMIN','Закрыть','https://revokedshop.duckdns.org/apk-admin']: strings.add(x)
short=lambda t:t[0] if len(t)==1 else 'L'
for r,p in protos:strings.add(short(r)+''.join(map(short,p)))
strings.update(types); ss=sorted(strings,key=lambda x:x.encode('utf-16-be')); si={x:i for i,x in enumerate(ss)};tt=sorted(types,key=si.get);ti={x:i for i,x in enumerate(tt)};pp=sorted(protos,key=lambda x:(ti[x[0]],tuple(ti[t] for t in x[1])));pi={x:i for i,x in enumerate(pp)};mm=sorted(refs,key=lambda x:(ti[x[0]],si[x[1]],pi[(x[2],x[3])]));mi={x:i for i,x in enumerate(mm)}
def invoke(op,k,*regs):
 assert len(regs)<=5 and all(0<=x<16 for x in regs)
 rr=list(regs)+[0]*5;return [op|((rr[4] if len(regs)==5 else 0)<<8)|(len(regs)<<12),mi[k],rr[0]|rr[1]<<4|rr[2]<<8|rr[3]<<12]
def new(r,t):return [0x22|(r<<8),ti[t]]
def c4(r,v):assert -8<=v<=7;return [0x12|(r<<8)|((v&15)<<12)]
def c16(r,v):return [0x13|r<<8,v&65535]
def cs(r,s):return [0x1a|r<<8,si[s]]
def moveobj(r):return [0x0c|r<<8]
def ret():return [0x0e]
def flatten(*a):return sum(a,[])
code={ctor:(1,1,1,flatten(invoke(0x70,baseinit,0),ret())),create:(8,2,5,flatten(invoke(0x6f,basecreate,6,7),new(0,BTN),invoke(0x70,binit,0,6),cs(1,'ADMIN'),invoke(0x6e,btext,0,1),invoke(0x6e,blistener,0,6),new(1,LP),c4(2,-2),c4(3,-2),c16(4,49),invoke(0x70,lpinit,1,2,3,4),c4(2,0),c16(3,12),invoke(0x6e,margins,1,2,3,2,2),invoke(0x6e,add,6,0,1),ret())),click:(8,2,3,flatten(new(0,WV),invoke(0x70,winit,0,6),invoke(0x6e,getsettings,0),moveobj(1),c4(2,1),invoke(0x6e,js,1,2),c4(2,0),invoke(0x6e,fileaccess,1,2),invoke(0x6e,contentaccess,1,2),new(1,WC),invoke(0x70,wcinit,1),invoke(0x6e,setwclient,0,1),new(1,CH),invoke(0x70,chinit,1),invoke(0x6e,setch,0,1),cs(1,'https://revokedshop.duckdns.org/apk-admin'),invoke(0x6e,load,0,1),new(1,BUILDER),invoke(0x70,dinit,1,6),cs(2,'REVOKED ADMIN'),invoke(0x6e,title,1,2),invoke(0x6e,setview,1,0),cs(2,'Закрыть'),c4(3,0),invoke(0x6e,neg,1,2,3),invoke(0x6e,show,1),moveobj(0),invoke(0x6e,window,0),moveobj(1),c4(2,-1),invoke(0x6e,layout,1,2,2),ret()))}
# fixed sections
hdr=112; so=hdr; to=so+4*len(ss); po=to+4*len(tt); mo=po+12*len(pp); co=mo+8*len(mm); dataoff=co+32; b=bytearray(dataoff); maps=[(0,1,0),(1,len(ss),so),(2,len(tt),to),(3,len(pp),po),(5,len(mm),mo),(6,1,co)]
def align():b.extend(b'\0'*((-len(b))%4))
# string data
start=len(b);st=[]
for x in ss:st.append(len(b));b.extend(ul(len(x.encode('utf-16-le'))//2)+x.encode('utf8')+b'\0')
maps.append((0x2002,len(ss),start))
# type lists
align(); start=len(b); lists={}
for p in sorted({p for r,p in pp if p}|{(I,)},key=lambda p:tuple(ti[t] for t in p)):
 align();lists[p]=len(b);b.extend(U(len(p))+b''.join(H(ti[t]) for t in p))
maps.append((0x1001,len(lists),start))
# code items
align();start=len(b);offs={}
for k in sorted(code,key=mi.get):
 align();offs[k]=len(b);reg,ins,out,inst=code[k];b.extend(struct.pack('<4H2I',reg,ins,out,0,0,len(inst))+b''.join(H(x) for x in inst))
maps.append((0x2001,len(code),start))
# class data
start=len(b);b.extend(ul(0)+ul(0)+ul(1)+ul(2));b.extend(ul(mi[ctor])+ul(0x10001)+ul(offs[ctor]));last=0
for k in sorted([create,click],key=mi.get):b.extend(ul(mi[k]-last)+ul(4 if k==create else 1)+ul(offs[k]));last=mi[k]
maps.append((0x2000,1,start));align();mapoff=len(b);maps.append((0x1000,1,mapoff));maps.sort(key=lambda x:x[2]);b.extend(U(len(maps)))
for t,n,o in maps:b.extend(struct.pack('<HHII',t,0,n,o))
# populate fixed sections
for i,o in enumerate(st):struct.pack_into('<I',b,so+4*i,o)
for i,t in enumerate(tt):struct.pack_into('<I',b,to+4*i,si[t])
for i,(r,p) in enumerate(pp):struct.pack_into('<III',b,po+12*i,si[short(r)+''.join(map(short,p))],ti[r],lists.get(p,0))
for i,(c,n,r,p) in enumerate(mm):struct.pack_into('<HHI',b,mo+8*i,ti[c],pi[r,p],si[n])
struct.pack_into('<8I',b,co,ti[C],1,ti[P],lists[(I,)],0xffffffff,0,start,0)
b[:8]=b'dex\n035\0';struct.pack_into('<20I',b,32,len(b),112,0x12345678,0,0,mapoff,len(ss),so,len(tt),to,len(pp),po,0,0,len(mm),mo,1,co,len(b)-dataoff,dataoff);b[12:32]=hashlib.sha1(b[32:]).digest();struct.pack_into('<I',b,8,zlib.adler32(b[12:])&0xffffffff)
Path('/tmp/apkadmin/classes4.dex').write_bytes(b);print('dex generated',len(b),'bytes',len(mm),'method refs')
