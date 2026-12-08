#!/usr/bin/env python3
"""Copy only original recycler transforms into this isolated branch, before its first save."""
import argparse, json, math, os, pathlib, tempfile
p=argparse.ArgumentParser();p.add_argument('world_save',type=pathlib.Path);a=p.parse_args()
root=pathlib.Path(__file__).resolve().parent.parent
if (root/'rust_test_players_v1.json').exists() or (root/'control.sock').exists():raise SystemExit('Stop server; import only before the first world save.')
path=root/'01_SURVIVAL_1X_7778/special_layout_solo.json';data=json.loads(path.read_text());raw=json.loads(a.world_save.read_text());rows=raw.get('recyclers',[])
if not isinstance(rows,list) or len(rows)>100:raise SystemExit('Invalid recycler list or >100 positions')
new=[]
for r in rows:
    pos=r['pos'];yaw=r.get('yaw',0)
    if not isinstance(pos,list) or len(pos)!=3 or not all(isinstance(x,(int,float)) and math.isfinite(x) and abs(x)<10000 for x in [*pos,yaw]):raise SystemExit('Invalid position')
    if abs(pos[0])>1536 or abs(pos[2])>1536:raise SystemExit('Outside map')
    if any(math.dist(pos,e['position'])<2 for e in new):raise SystemExit('Overlapping recycler coordinates; nothing written')
    new.append(dict(kind='recycler',prefab='Resources/objects/recycler.prefab',position=pos,yaw=yaw,health=100.))
data['layout']=[e for e in data['layout'] if e['kind']!='recycler']+new;data['source_recycler_save']=True
fd,tmp=tempfile.mkstemp(dir=path.parent,prefix='.layout-')
try:
    with os.fdopen(fd,'w') as f:json.dump(data,f,ensure_ascii=False,indent=2);f.write('\n');f.flush();os.fsync(f.fileno())
    os.replace(tmp,path)
finally:
    if os.path.exists(tmp):os.unlink(tmp)
print(f'Imported {len(new)} recycler positions. Original world untouched.')
