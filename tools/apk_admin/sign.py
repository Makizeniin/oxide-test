from pathlib import Path
import zipfile,struct,copy,re,hashlib,os,getpass
storepass=os.environ.get("REVOKED_SIGN_PASSWORD") or getpass.getpass("Signing key password: ")
from cryptography.hazmat.primitives.serialization import pkcs12,Encoding,PublicFormat
from cryptography.hazmat.primitives.asymmetric import padding
from cryptography.hazmat.primitives import hashes
src=Path('/mnt/data/OXIDE_FLASHBACK_8877_SIGNED.apk'); unsigned=Path('/tmp/apkadmin/unsigned.apk'); signed1=Path('/tmp/apkadmin/v1.apk'); aligned=Path('/tmp/apkadmin/aligned.apk'); result=Path('/mnt/data/OXIDE_FLASHBACK_8877_ADMIN.apk')
patches={}
def copyzip(source,dest,patch=False,align=False):
 with zipfile.ZipFile(source) as a, zipfile.ZipFile(dest,'w',allowZip64=False,compresslevel=1) as b:
  for info in sorted(a.infolist(),key=lambda i:i.header_offset):
   n=info.filename
   if patch and re.fullmatch(r'META-INF/(MANIFEST\.MF|[^/]+\.(SF|RSA|DSA|EC))',n,re.I):continue
   data=a.read(info)
   if patch and n=="AndroidManifest.xml":data=Path("/tmp/apkadmin/AndroidManifest.xml").read_bytes()
   if patch and n in patches:
    d=bytearray(data)
    for off,old,new in patches[n]:
     assert struct.unpack_from('<I',d,off)[0]==old,(n,hex(off));struct.pack_into('<I',d,off,new)
    data=d
   i=copy.copy(info);i.extra=b'';i.flag_bits=0
   if align and i.compress_type==zipfile.ZIP_STORED:
    offset=b.fp.tell()+30+len(n.encode('utf-8'))
    boundary=4096 if n.startswith('lib/') and n.endswith('.so') else 4
    pad=(-offset)%boundary
    if pad:
     if pad<4:pad+=boundary
     i.extra=struct.pack('<HH',0xd935,pad-4)+bytes(pad-4)
   b.writestr(i,data)
  if patch:b.writestr("classes4.dex",Path("/tmp/apkadmin/classes4.dex").read_bytes(),compress_type=zipfile.ZIP_DEFLATED)
copyzip(src,unsigned,patch=True)
print('Activity and classes4.dex added; existing native game code unchanged',flush=True)
import subprocess
subprocess.run(['jarsigner','-keystore','/mnt/data/files/rvk.jks','-storepass',storepass,'-keypass',storepass,'-sigalg','SHA256withRSA','-digestalg','SHA-256','-signedjar',str(signed1),str(unsigned),'rvk'],check=True,stdout=subprocess.PIPE,stderr=subprocess.STDOUT)
copyzip(signed1,aligned,align=True)
b=aligned.read_bytes(); e=b.rfind(b'PK\x05\x06'); assert e>=0 and e+22==len(b);cd=struct.unpack_from('<I',b,e+16)[0]; assert b[cd:cd+4]==b'PK\x01\x02'
u32=lambda n:struct.pack('<I',n)
u64=lambda n:struct.pack('<Q',n)
lp=lambda x:u32(len(x))+x
def digest(sections):
 chunks=[]
 for section in sections:
  for i in range(0,len(section),1024*1024):
   c=section[i:i+1024*1024];chunks.append(hashlib.sha256(b'\xa5'+u32(len(c))+c).digest())
 return hashlib.sha256(b'\x5a'+u32(len(chunks))+b''.join(chunks)).digest()
key,cert,_=pkcs12.load_key_and_certificates(Path('/mnt/data/files/rvk.jks').read_bytes(),storepass.encode());alg=u32(0x0103)
d=digest([b[:cd],b[cd:e],b[e:]])
signed_data=lp(lp(alg+lp(d)))+lp(lp(cert.public_bytes(Encoding.DER)))+lp(b'')
sig=key.sign(signed_data,padding.PKCS1v15(),hashes.SHA256())
public=key.public_key().public_bytes(Encoding.DER,PublicFormat.SubjectPublicKeyInfo)
signer=lp(signed_data)+lp(lp(alg+lp(sig)))+lp(public)
value=lp(lp(signer));pair=u64(len(value)+4)+u32(0x7109871a)+value
size=len(pair)+24;block=u64(size)+pair+u64(size)+b'APK Sig Block 42'
end=bytearray(b[e:]);struct.pack_into('<I',end,16,cd+len(block));result.write_bytes(b[:cd]+block+b[cd:e]+end)
# Re-read resulting signed bytes and independently validate framing, content digest and signature.
b=result.read_bytes();e=b.rfind(b'PK\x05\x06');cd2=struct.unpack_from('<I',b,e+16)[0];assert b[cd2-16:cd2]==b'APK Sig Block 42';size=struct.unpack_from('<Q',b,cd2-24)[0];start=cd2-size-8;assert start==cd;assert struct.unpack_from('<Q',b,start)[0]==size
pos=start+8;pair_size=struct.unpack_from('<Q',b,pos)[0];assert struct.unpack_from('<I',b,pos+8)[0]==0x7109871a
val=b[pos+12:pos+8+pair_size]
def get(buf):
 n=struct.unpack_from('<I',buf)[0];assert 4+n<=len(buf);return buf[4:4+n],buf[4+n:]
seq,rest=get(val);assert not rest;sr,rest=get(seq);assert not rest;sd,tail=get(sr);sigs,tail=get(tail);pk,tail=get(tail);assert not tail
from cryptography.hazmat.primitives.serialization import load_der_public_key
sigrec,tail=get(sigs);assert not tail and sigrec[:4]==alg;sig2,tail=get(sigrec[4:]);assert not tail;load_der_public_key(pk).verify(sig2,sd,padding.PKCS1v15(),hashes.SHA256());digseq,tail=get(sd);digrec,tail2=get(digseq);assert not tail2 and digrec[:4]==alg;expected,_=get(digrec[4:]);eocd=bytearray(b[e:]);struct.pack_into('<I',eocd,16,start);assert expected==digest([b[:start],b[cd2:e],eocd])
with zipfile.ZipFile(result) as z:
 assert z.testzip() is None
 assert z.read("classes4.dex")==Path("/tmp/apkadmin/classes4.dex").read_bytes()
 assert z.read("AndroidManifest.xml")==Path("/tmp/apkadmin/AndroidManifest.xml").read_bytes()
 with zipfile.ZipFile(src) as old:
  for abi in ("arm64-v8a","armeabi-v7a"):
   n="lib/"+abi+"/libil2cpp.so"; assert old.getinfo(n).CRC==z.getinfo(n).CRC

 for n,pp in patches.items():
  a=z.read(n)
  for off,old,new in pp:assert struct.unpack_from('<I',a,off)[0]==new
 for i in z.infolist():
  if i.compress_type==zipfile.ZIP_STORED:
   h=b[i.header_offset:i.header_offset+30];nl,el=struct.unpack_from('<HH',h,26);assert (i.header_offset+30+nl+el)%4==0,i.filename
print('APK v2 signature, digest, ZIP CRC, alignment and patch offsets verified',flush=True)
