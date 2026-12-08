import struct
from pathlib import Path
import zipfile
U=lambda n:struct.pack('<I',n)
def replace_activity(b):
 p=8;t,h,n=struct.unpack_from('<HHI',b,p);sc,st,flags,start,ss=struct.unpack_from('<5I',b,p+8);assert t==1 and h==28 and not st and flags==256
 old=b'com.unity3d.player.UnityPlayerActivity';new=b'com.oxide.oxideflashback.AdminActivity'
 rows=[];count=0
 for i in range(sc):
  off=p+start+struct.unpack_from('<I',b,p+h+4*i)[0];q=off
  for _ in range(2):q+=2 if b[q]&128 else 1
  end=b.index(0,q)+1;v=b[q:end-1]
  if v==old:
   rows.append(bytes([len(new),len(new)])+new+b'\0');count+=1
  else:rows.append(b[off:end])
 assert count==1
 offsets=[];data=b''
 for r in rows:offsets.append(len(data));data+=r
 data+=b'\0'*((-len(data))%4);size=28+4*sc+len(data);chunk=struct.pack('<HHI5I',1,28,size,sc,0,flags,28+4*sc,0)+b''.join(map(U,offsets))+data
 result=b[:4]+U(len(b)-n+size)+chunk+b[p+n:];assert new in result and len(result)==struct.unpack_from('<I',result,4)[0];return result
if __name__=='__main__':
 with zipfile.ZipFile('/mnt/data/OXIDE_FLASHBACK_8877_SIGNED.apk') as z:b=z.read('AndroidManifest.xml')
 Path('/tmp/apkadmin/AndroidManifest.xml').write_bytes(replace_activity(b))
