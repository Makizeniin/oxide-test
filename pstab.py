#!/usr/bin/env python3
# pstab.py — STAB: стабильность построек (как в оригинальном клиенте) + снижение лагов.
# Использование:  python3 pstab.py /workspaces/oxide-test/rust_state
# Один файл: модуль stability.rs встроен ниже.
# Сначала ПРОВЕРЯЕТ все якоря; если хоть один не найден/не уникален — ничего не пишет.
import os, re, sys, shutil

STABILITY_RS = r'''//! STAB: Rust-style structural stability for wooden construction.
//!
//! The original client (Oxide.Building.BuildingPiece) carries a `stability` value,
//! `supports`/`links` and `HasSupport()`: a piece is only valid while it is connected to a
//! foundation through supporting neighbours, and the value shrinks with every hop. The old
//! server only checked plain connectivity (3.6 m links), so a chain of floors could grow
//! sideways without limit. This module computes the missing value.
//!
//! Model (all distances in metres, pivots as exported from the APK prefabs):
//! * foundation (index 0,1) is a root with stability 1.0;
//! * a wall/doorway/window frame (4..=6) stands on a foundation (same level) or on a floor
//!   (its pivot is ~3 m above the floor pivot) or on a wall below it  -> x `v`;
//! * a floor/ceiling (2,3) has its pivot on the same level as the walls below it, so a wall
//!   below an edge carries it -> x `v`;
//! * a floor next to another floor (or a ground foundation) of the same level is a
//!   cantilever -> x `h` per hop;
//! * stairs and door/window inserts are leaves: they need a support but never carry anything.
//! A piece is valid while its stability is >= `min`. Stability only depends on the chain
//! to the best support, so it can be evaluated locally.
use std::collections::{BinaryHeap,HashMap};

#[derive(Clone,Copy,Debug)]
pub struct Params{pub min:f64,pub v:f64,pub h:f64}
impl Params{
 /// `REVOKED_STABILITY=0` switches the whole system off.
 pub fn enabled()->bool{std::env::var("REVOKED_STABILITY").map(|v|v.trim()!="0").unwrap_or(true)}
 /// `REVOKED_STAB_COLLAPSE=1` makes destruction use stability instead of plain connectivity.
 pub fn collapse_enabled()->bool{std::env::var("REVOKED_STAB_COLLAPSE").map(|v|v.trim()=="1").unwrap_or(false)}
 pub fn from_env()->Self{
  fn get(k:&str,d:f64)->f64{std::env::var(k).ok().and_then(|s|s.trim().parse::<f64>().ok()).filter(|x|x.is_finite()&&*x>0.&&*x<1.).unwrap_or(d)}
  Self{min:get("REVOKED_STAB_MIN",0.25),v:get("REVOKED_STAB_V",0.95),h:get("REVOKED_STAB_H",0.6)}
 }
}

#[derive(Clone,Copy,Debug)]
pub struct Node{pub index:usize,pub pos:[f64;3]}

#[derive(Clone,Copy,PartialEq,Eq)]
enum Class{Fnd,Flr,Wall,Stair,Leaf}

fn class(index:usize)->Option<Class>{
 match index{
  0|1=>Some(Class::Fnd),
  2|3=>Some(Class::Flr),
  4..=6=>Some(Class::Wall),
  7..=9=>Some(Class::Stair),
  10..=13=>Some(Class::Leaf),
  _=>None,
 }
}

/// Support factor of `b` (supporter) for `a` (supported). `h` is the horizontal distance,
/// `dy` = a.y - b.y, `d3` the 3D distance.
fn factor(b:Class,a:Class,h:f64,dy:f64,d3:f64,p:&Params)->Option<f64>{
 match (b,a){
  (Class::Fnd,Class::Wall)=>(h<=2.0&&(-0.8..=1.2).contains(&dy)).then_some(p.v),
  (Class::Flr,Class::Wall)=>(h<=2.0&&(2.2..=3.7).contains(&dy)).then_some(p.v),
  (Class::Wall,Class::Wall)=>(h<=0.8&&(2.2..=3.7).contains(&dy)).then_some(p.v),
  (Class::Wall,Class::Flr)=>(h<=2.0&&(-0.8..=1.2).contains(&dy)).then_some(p.v),
  (Class::Fnd,Class::Flr)=>(h<=3.45&&(-0.8..=1.2).contains(&dy)).then_some(p.h),
  (Class::Flr,Class::Flr)=>(h<=3.45&&dy.abs()<=0.8).then_some(p.h),
  (Class::Fnd|Class::Flr|Class::Wall,Class::Stair)=>(d3<=4.6).then_some(0.9),
  (Class::Wall,Class::Leaf)=>(h<=1.2&&(-0.8..=2.2).contains(&dy)).then_some(0.95),
  _=>None,
 }
}

const CELL:f64=5.0;
fn key(q:[f64;3])->[i32;3]{[(q[0]/CELL).floor() as i32,(q[1]/CELL).floor() as i32,(q[2]/CELL).floor() as i32]}
fn around(grid:&HashMap<[i32;3],Vec<usize>>,k:[i32;3])->Vec<usize>{
 let mut out=Vec::new();
 for dx in -1..=1{for dy in -1..=1{for dz in -1..=1{
  if let Some(v)=grid.get(&[k[0]+dx,k[1]+dy,k[2]+dz]){out.extend_from_slice(v);}
 }}}
 out
}

/// Stability of every node (0.0 = unsupported or below `p.min`). Foundations are 1.0.
pub fn solve(nodes:&[Node],p:&Params)->Vec<f64>{
 let n=nodes.len();
 let mut s=vec![0.0f64;n];
 let cls:Vec<Option<Class>>=nodes.iter().map(|x|class(x.index)).collect();
 let mut grid:HashMap<[i32;3],Vec<usize>>=HashMap::new();
 for i in 0..n{if cls[i].is_some(){grid.entry(key(nodes[i].pos)).or_default().push(i);}}
 // A floor that sits right above a foundation is a ceiling, not a ground-level extension:
 // neighbouring foundations must not count as its support, only walls and other floors do.
 let mut over=vec![false;n];
 for j in 0..n{
  if cls[j]!=Some(Class::Flr){continue;}
  let b=nodes[j].pos;
  over[j]=around(&grid,key(b)).into_iter().any(|k|{
   if cls[k]!=Some(Class::Fnd){return false;}
   let a=nodes[k].pos;
   (a[0]-b[0]).hypot(a[2]-b[2])<1.2&&(-0.8..=1.2).contains(&(b[1]-a[1]))
  });
 }
 let mut heap:BinaryHeap<(u64,usize)>=BinaryHeap::new();
 for i in 0..n{if cls[i]==Some(Class::Fnd){s[i]=1.0;heap.push((1.0f64.to_bits(),i));}}
 while let Some((bits,i))=heap.pop(){
  let cur=f64::from_bits(bits);
  if cur<s[i]{continue;}
  let bc=match cls[i]{Some(c)=>c,None=>continue};
  if bc==Class::Stair||bc==Class::Leaf{continue;}
  let a=nodes[i].pos;
  for j in around(&grid,key(a)){
   if j==i{continue;}
   let ac=match cls[j]{Some(c)=>c,None=>continue};
   if ac==Class::Fnd{continue;}
   if bc==Class::Fnd&&ac==Class::Flr&&over[j]{continue;}
   let b=nodes[j].pos;
   let h=(a[0]-b[0]).hypot(a[2]-b[2]);
   let dy=b[1]-a[1];
   let d3=(h*h+dy*dy).sqrt();
   if let Some(f)=factor(bc,ac,h,dy,d3,p){
    let v=cur*f;
    if v>=p.min&&v>s[j]+1e-12{s[j]=v;heap.push((v.to_bits(),j));}
   }
  }
 }
 s
}

#[cfg(test)]
mod tests{
 use super::*;
 fn par()->Params{Params{min:0.25,v:0.95,h:0.6}}
 fn nd(index:usize,x:f64,y:f64,z:f64)->Node{Node{index,pos:[x,y,z]}}
 fn ok(nodes:&mut Vec<Node>,n:Node)->bool{nodes.push(n);let s=solve(nodes,&par());let good=s[nodes.len()-1]>=0.25;if !good{nodes.pop();}good}
 /// 1x1 house: foundation, four edge walls.
 fn house()->Vec<Node>{vec![nd(0,0.,0.,0.),nd(4,1.5,0.,0.),nd(4,-1.5,0.,0.),nd(4,0.,0.,1.5),nd(4,0.,0.,-1.5)]}
 #[test]fn roof_over_walls_is_stable(){let mut v=house();assert!(ok(&mut v,nd(2,0.,0.,0.)));}
 #[test]fn lone_floating_floor_is_rejected(){let mut v=vec![nd(0,0.,0.,0.)];assert!(!ok(&mut v,nd(2,0.,9.,0.)));}
 #[test]fn wall_without_foundation_is_rejected(){let mut v=Vec::new();assert!(!ok(&mut v,nd(4,0.,0.,0.)));}
 #[test]fn roof_without_walls_is_rejected(){let mut v=vec![nd(0,0.,0.,0.)];assert!(!ok(&mut v,nd(2,0.,0.,0.)));}
 #[test]fn endless_ceiling_is_limited(){
  let mut v=house();assert!(ok(&mut v,nd(2,0.,0.,0.)));
  let mut placed=0;
  for k in 1..20{if ok(&mut v,nd(2,3.*k as f64,0.,0.)){placed+=1;}else{break;}}
  assert!(placed>=1&&placed<=3,"placed {placed}");
 }
 #[test]fn ground_extension_from_foundation_is_limited(){
  let mut v=vec![nd(0,0.,0.,0.)];let mut placed=0;
  for k in 1..20{if ok(&mut v,nd(2,3.*k as f64,0.,0.)){placed+=1;}else{break;}}
  assert_eq!(placed,2);
 }
 #[test]
 fn big_slab_without_inner_support_is_limited(){
  // 9x9 foundations with perimeter walls only: the roof centre must be refused.
  let mut v=Vec::new();
  for i in 0..9{for j in 0..9{v.push(nd(0,3.*i as f64,0.,3.*j as f64));}}
  for i in 0..9{
   v.push(nd(4,3.*i as f64,0.,-1.5));v.push(nd(4,3.*i as f64,0.,3.*8.+1.5));
   v.push(nd(4,-1.5,0.,3.*i as f64));v.push(nd(4,3.*8.+1.5,0.,3.*i as f64));
  }
  let mut cells:Vec<(i32,i32)>=Vec::new();
  for i in 0..9{for j in 0..9{cells.push((i,j));}}
  cells.sort_by_key(|&(i,j)|i.min(j).min(8-i).min(8-j));
  let mut rejected=0;
  for (i,j) in cells{if !ok(&mut v,nd(2,3.*i as f64,0.,3.*j as f64)){rejected+=1;}}
  assert!(rejected>0);
 }
}
'''

root = sys.argv[1] if len(sys.argv) > 1 else "/workspaces/oxide-test/rust_state"
here = os.path.dirname(os.path.abspath(__file__))
src = os.path.join(root, "src")
P = {
    "lib": os.path.join(src, "lib.rs"),
    "bld": os.path.join(src, "building.rs"),
    "srv": os.path.join(src, "bin", "game_server_test.rs"),
    "new": os.path.join(src, "stability.rs"),
}
for k in ("lib", "bld", "srv"):
    if not os.path.isfile(P[k]):
        sys.exit(f"НЕТ ФАЙЛА {P[k]} — неверный путь к rust_state?")
if not os.path.isfile(os.path.join(root, "Cargo.toml")):
    sys.exit("в этой папке нет Cargo.toml — это не rust_state")

T = {k: open(P[k], encoding="utf-8").read() for k in ("lib", "bld", "srv")}
if "STAB" in T["bld"] or "stability" in T["lib"]:
    sys.exit("STAB уже применён (маркер найден) — повторно не трогаю")

errors = []
def once(name, text, anchor):
    n = text.count(anchor)
    if n != 1:
        errors.append(f"[{name}] якорь найден {n} раз (нужен ровно 1): {anchor[:90]}")
        return False
    return True
def sub(name, text, anchor, repl):
    if not once(name, text, anchor):
        return text
    return text.replace(anchor, repl, 1)

# ---------------------------------------------------------------- lib.rs
T["lib"] = sub("lib.rs", T["lib"], "pub mod building;", "pub mod building;\npub mod stability;")

# ---------------------------------------------------------------- building.rs
b = T["bld"]

# A. поле sent в Buildings (регуляркой — вдруг в живом дереве есть другие поля)
m = re.search(r"pub struct Buildings\{([^}]*)\}", b)
if not m or b.count("pub struct Buildings{") != 1:
    errors.append("[building.rs] не найден pub struct Buildings{...}")
else:
    fields = m.group(1).rstrip()
    if fields.endswith(","):
        fields = fields[:-1]
    b = b[:m.start()] + "pub struct Buildings{" + fields + ",sent:HashMap<u32,f64>}" + b[m.end():]

# B. рассылка здоровья от гниения: не чаще чем при изменении на 1% (STAB_LAG)
b = sub("building.rs/decay", b,
        "p.health=Some(e.health);changed.push(id);",
        "p.health=Some(e.health);let last=self.sent.get(&id).copied().unwrap_or(old);"
        "if (last-e.health).abs()>=e.max_health*0.01{self.sent.insert(id,e.health);changed.push(id);}")

# C. collapse_unsupported: новая версия через стабильность, старая остаётся как legacy
OLD_HDR = "pub fn collapse_unsupported(&mut self,w:&mut World,near:&[[f64;3]])->Vec<u32>{"
NEW_COLLAPSE = '''pub fn collapse_unsupported(&mut self,w:&mut World,near:&[[f64;3]])->Vec<u32>{
  // STAB: по умолчанию остаётся старая связность; новая стабильность — REVOKED_STAB_COLLAPSE=1.
  use crate::stability as st;
  if !st::Params::enabled()||!st::Params::collapse_enabled(){return self.collapse_unsupported_legacy(w,near);}
  if near.is_empty(){return Vec::new();}
  const RADIUS:f64=20.;
  let params=st::Params::from_env();
  let (ids,nodes)=self.stab_nodes(w,near,RADIUS+60.);
  let s=st::solve(&nodes,&params);
  let mut removed=Vec::new();
  for ((&id,n),&v) in ids.iter().zip(nodes.iter()).zip(s.iter()){
   if n.index>=2&&v<params.min&&near.iter().any(|&q|dist(n.pos,q)<RADIUS){removed.push(id);}
  }
  for &id in &removed{w.remove(id);if let Some(p)=self.pieces.remove(&id){self.record_removed_floor(p);}}
  removed
 }
 fn collapse_unsupported_legacy(&mut self,w:&mut World,near:&[[f64;3]])->Vec<u32>{'''
b = sub("building.rs/collapse", b, OLD_HDR, NEW_COLLAPSE)

# F. методы Buildings: stab_nodes + stability_check (перед damage_piece)
DMG = "pub fn damage_piece(&mut self,w:&mut World,id:u32,damage:f64)->io::Result<bool>{"
STAB_METHODS = '''/// STAB: конструкции в радиусе `radius` (по горизонтали) от любой из точек — узлы для решателя.
 fn stab_nodes(&self,w:&World,centers:&[[f64;3]],radius:f64)->(Vec<u32>,Vec<crate::stability::Node>){
  let mut ids=Vec::new();let mut nodes=Vec::new();
  for (&id,p) in &self.pieces{
   if p.index>=14||w.get(id).is_none(){continue;}
   if centers.iter().any(|c|(p.pos[0]-c[0]).hypot(p.pos[2]-c[2])<=radius){ids.push(id);nodes.push(crate::stability::Node{index:p.index,pos:p.pos});}
  }
  (ids,nodes)
 }
 /// STAB: серверная проверка опоры при установке (фундаменты — корни, их проверяет Game::stab_ground_ok).
 pub fn stability_check(&self,w:&World,index:usize,pos:[f64;3])->io::Result<()>{
  use crate::stability as st;
  if !st::Params::enabled()||index<2||index>9{return Ok(());}
  let params=st::Params::from_env();
  let (_,mut nodes)=self.stab_nodes(w,&[pos],80.);
  let near=nodes.iter().any(|n|(n.pos[0]-pos[0]).hypot(n.pos[2]-pos[2])<6.);
  let mut nb:Vec<(f64,usize,f64)>=nodes.iter().map(|n|((n.pos[0]-pos[0]).hypot(n.pos[2]-pos[2]),n.index,n.pos[1]-pos[1])).collect();
  nb.sort_by(|a,b|a.0.total_cmp(&b.0));nb.truncate(4);
  nodes.push(st::Node{index,pos});
  let s=st::solve(&nodes,&params);
  let me=s[nodes.len()-1];
  if me>=params.min{eprintln!("STAB OK index={index} stability={me:.2}");return Ok(());}
  eprintln!("STAB REJECT index={index} pos=[{:.2},{:.2},{:.2}] nearest(h,idx,dy)={:?}",pos[0],pos[1],pos[2],nb);
  Err(bad(if near{"Нестабильно: слишком большой навес. Добавьте стены или опору ближе"}else{"Нестабильно: нужна опора (фундамент или стена) рядом"}))
 }
 '''
b = sub("building.rs/damage_piece", b, DMG, STAB_METHODS + DMG)

# D. фундамент не должен висеть в воздухе (Game::stab_ground_ok)
PB = "pub fn place_building(&mut self,p:&mut Player,owner:&str,req:Placement)->io::Result<u32>{"
GROUND = '''/// STAB: фундамент — корень стабильности, значит не может висеть над землёй.
 fn stab_ground_ok(&self,pos:[f64;3])->bool{
  if !crate::stability::Params::enabled(){return true;}
  let mut low=f64::INFINITY;
  for (dx,dz) in [(0.,0.),(1.4,1.4),(1.4,-1.4),(-1.4,1.4),(-1.4,-1.4)]{
   match self.terrain.height(pos[0]+dx,pos[2]+dz){Some(h)=>low=low.min(h),None=>return true}
  }
  if pos[1]<=low+4.5{return true;}
  self.scene.floor_below(pos).is_some_and(|f|f.is_finite()&&pos[1]-f<=1.5&&pos[1]-f>=-1.5)
 }
 '''
b = sub("building.rs/place_building", b, PB, GROUND + PB)

# E. вызов проверки в place_building_with_skins (структурная ветка, до списания дерева)
CALL = ('if i<2{if !self.stab_ground_ok(req.pos){return Err(bad("Фундамент должен стоять на земле"));}}'
        'else if i<10{self.buildings.stability_check(&self.world,i,req.pos)?;}\n  ')
anchor_list = [
    'let mut slots=p.slots.clone();crafting::consume(&mut slots,&BTreeMap::from([("log".into(),COST[i])]))',
    'let nearby=self.world.nearby_pieces(req.pos)?;',
]
done = False
for a in anchor_list:
    if b.count(a) == 1:
        b = b.replace(a, CALL + a, 1)
        done = True
        break
if not done:
    errors.append("[building.rs/call] нет подходящего якоря для вызова stability_check")
T["bld"] = b

# ---------------------------------------------------------------- game_server_test.rs
s = T["srv"]
s = sub("srv/struct", s, "extra_dirty:bool,", "extra_dirty:bool,next_extra_full:f64,")
s = sub("srv/init", s, "extra_dirty:false,", "extra_dirty:false,next_extra_full:0.,")
s = sub("srv/capture_active", s,
        "if self.extra_dirty||!self.peers.is_empty()||self.saves.extra().is_some(){self.snapshot_extra(now);}",
        "if self.extra_dirty||(now>=self.next_extra_full&&(!self.peers.is_empty()||self.saves.extra().is_some())){self.next_extra_full=now+30.;self.snapshot_extra(now);}")
s = sub("srv/decay", s,
        "let _=q.out.send(msgs,now);}self.capture_extra(now);}",
        "let _=q.out.send(msgs,now);}if now>=self.next_extra_full{self.capture_extra(now);}}")
T["srv"] = s

if errors:
    print("ПАТЧ НЕ ПРИМЕНЁН, ничего не записано:")
    for e in errors:
        print("  -", e)
    sys.exit(1)

# ---------------------------------------------------------------- sanity перед записью
def bal(t):
    return (t.count("{") - t.count("}"), t.count("(") - t.count(")"), t.count("[") - t.count("]"))
orig = {k: open(P[k], encoding="utf-8").read() for k in ("lib", "bld", "srv")}
for k in ("bld", "srv"):
    if bal(orig[k]) != bal(T[k]):
        sys.exit(f"БАЛАНС СКОБОК нарушен в {P[k]}: было {bal(orig[k])}, стало {bal(T[k])} — не пишу")

for k in ("lib", "bld", "srv"):
    shutil.copy2(P[k], P[k] + ".pre_stab")
    open(P[k], "w", encoding="utf-8").write(T[k])
open(P["new"], "w", encoding="utf-8").write(STABILITY_RS)
print("OK: STAB применён. Бэкапы: *.pre_stab")
print("Дальше: bash build_fast_release.sh  (должно быть 'Compiling revoked-state', не 'Finished in 0.06s')")
