#!/usr/bin/env python3
"""Offline extraction from an unpacked original SOLO directory. No listeners or service startup.
Outputs deterministic spawn positions and resolved loot/recycler recipes. Run against a disposable
copy of original source. Recycler positions only imported if supplied in world_save.json.
"""
import sys, json, random, pathlib
source, destination = map(lambda p:pathlib.Path(p).resolve(), sys.argv[1:])
sys.path.insert(0,str(source))
from world import World
from srv_1 import SrvPart1
from srv_2 import SrvPart2
from srv_3 import SrvPart3
from config import CRATE_PREFABS, ZONE_CRATES, ANIMAL_STATS, ANIMAL_LOOT, RECYCLE_TIME, LOOT_TABLES
class Export(SrvPart1,SrvPart2,SrvPart3): pass
s=Export.__new__(Export); s.sessions={}; s.special_ids=set(); s.piece_info={}; s.animals={}
s.gameplay=json.loads((source/'gameplay_manifest.json').read_text()); s.items=s.gameplay['items']; s.world=World(s); s.world.refresh_near=lambda *a,**k:None
s.lootbox=None; s.load_lootbox(); random.seed(55021); s.populate_animals()
layout=[]
for nid,a in sorted(s.animals.items()):
    e=s.world.entities[nid]; layout.append(dict(kind='animal',prefab=e.prefab,position=e.position,yaw=e.yaw,health=a['hp'],animal=a['kind']))
known=set(s.items)
for zone in s.world.zones:
    if zone['kind'] not in ZONE_CRATES: continue
    for kind,prefab in CRATE_PREFABS.items():
        points=s.lootbox_points(zone,kind)
        if not points and s.random_crates_enabled(zone) and kind in ZONE_CRATES[zone['kind']]:
            raise ValueError('Random crate layout not supported by this exporter; source has fixed points')
        cfg=s.box_settings(zone['name'],zone['kind'],kind); key='gas' if zone['kind']=='gas' else kind
        loot=[]
        for name,lo,hi,weight in cfg['loot'] or LOOT_TABLES[key]:
            names=s.loot_pool(name[1:]) if name.startswith('~') else [s.canonical_item(name)]
            names=sorted({n for n in names if n in known})
            if names and lo>=1 and hi>=lo and weight>0: loot.append([names,lo,hi,weight])
        for x,z,lift in points:
            layout.append(dict(kind='crate',prefab=prefab,position=[x,s.world.terrain.height(x,z)+lift,z],yaw=0.,health=100.,zone=zone['name'],respawn=cfg['respawn'],rolls=[min(8,x+(zone['kind']=='radtown' and kind=='crate')) for x in cfg['rolls']],loot=loot))
world_save=source/'world_save.json'
if world_save.exists():
    for rec in json.loads(world_save.read_text()).get('recyclers',[]):
        layout.append(dict(kind='recycler',prefab='Resources/objects/recycler.prefab',position=rec['pos'],yaw=rec.get('yaw',0),health=100.))
# Source-specific item names, without unrecognized manifest entries.
yields={n:[[a,b] for a,b in s.recycle_yield(n) if a in known and b>0] for n in sorted(known)}
yields={n:y for n,y in yields.items() if y}
result=dict(layout=layout,recycle_yields=yields,recycle_time=RECYCLE_TIME,source_recycler_save=world_save.exists())
destination.write_text(json.dumps(result,ensure_ascii=False,indent=2)+'\n')
from collections import Counter
print(Counter(e['kind'] for e in layout),Counter(e.get('animal') for e in layout if e['kind']=='animal'),len(yields),'recipes')
