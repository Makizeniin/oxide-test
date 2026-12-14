//! Wooden construction and placement, using SOLO config.py / sess_3.py mappings.
//! Structural collapse follows SOLO srv_2; tier upgrades follow SOLO sess_2.
use crate::{gameplay::{Game,Player},world::{Entity,World}};
use revoked_core::{crafting,wire::Reader};
use serde::{Serialize,Deserialize};
use std::{collections::{BTreeMap,HashMap,HashSet},io,sync::Arc};
fn bad(s:&str)->io::Error{io::Error::other(s)}
const NAMES:[&str;16]=["foundation_wood","foundation_triangle","floor_wood","floor_triangle","wall_wood","doorway_wood","window_frame_wood","stairs_wood","l_shaped_stairs_wood","u_shaped_stairs_wood","window_wood","door_wood","door_metal","door_armored","high_wooden_wall","high_wooden_gates"];
const COST:[u32;16]=[25,25,15,15,20,15,15,15,15,15,15,0,0,0,20,0];
/// Session-local DEV override for the construction plan, using confirmed prefabs only.
pub fn plan_piece(name:&str)->io::Result<Option<usize>>{
 let n=name.to_ascii_lowercase();let i=match n.as_str(){"auto"|"off"=>return Ok(None),"foundation"=>0,"floor"=>2,"wall"=>4,"doorway"=>5,"window"|"window_frame"=>6,"stairs"=>7,"l_shaped_stairs"=>8,"u_shaped_stairs"=>9,_=>NAMES[..11].iter().position(|x|*x==n).ok_or_else(||bad("/piece <foundation|floor|wall|doorway|window|stairs|auto>"))?};Ok(Some(i))
}
pub fn plan_piece_name(i:Option<usize>)->&'static str{i.and_then(|v|NAMES.get(v).copied()).unwrap_or("auto")}
/// Validated server-wide client construction-index overrides.
#[derive(Default,Clone,Serialize,Deserialize)]
#[serde(transparent)]
pub struct BuildMap(BTreeMap<i64,usize>);
impl BuildMap {
 pub fn restore(v:&serde_json::Value)->io::Result<Self>{let m:Self=serde_json::from_value(v.clone()).map_err(io::Error::other)?;if m.0.len()>128||m.0.iter().any(|(&k,&v)|!(0..=127).contains(&k)||v>=11){return Err(bad("invalid build map"));}Ok(m)}
 pub fn resolve(&self,i:i64)->i64{self.0.get(&i).map(|&x|x as i64).unwrap_or(i)}
 pub fn set(&mut self,i:i64,name:&str)->io::Result<()> {if !(0..=127).contains(&i){return Err(bad("/map <0-127> <piece|auto>"));}match plan_piece(name)?{Some(n)=>{self.0.insert(i,n);},None=>{self.0.remove(&i);}}Ok(())}
 pub fn describe(&self)->String{if self.0.is_empty(){return "Переопределений нет".into();}self.0.iter().map(|(&i,&n)|format!("{i}={}",plan_piece_name(Some(n)))).collect::<Vec<_>>().join(", ")}
}
#[cfg(test)]mod map_tests{use super::*;#[test]fn map_roundtrip(){let mut m=BuildMap::default();m.set(42,"wall").unwrap();assert_eq!(m.resolve(42),4);assert_eq!(m.resolve(2),2);assert!(m.set(128,"floor").is_err());assert!(m.set(42,"unknown").is_err());let mut m=BuildMap::restore(&serde_json::to_value(m).unwrap()).unwrap();assert_eq!(m.resolve(42),4);m.set(42,"auto").unwrap();assert_eq!(m.resolve(42),42);assert!(BuildMap::restore(&serde_json::json!({"1":99})).is_err());}}
fn default_tier()->u8{1}
fn default_skin()->i32{-1}
fn tier_hp(i:usize,tier:u8)->f64{hp(i)*match tier{2=>2.,3=>4.,4=>5.,_=>1.}} fn hp(i:usize)->f64{match i{0|1|2|3=>250.,12=>400.,13=>800.,14=>400.,15=>500.,_=>200.}}
fn dist(a:[f64;3],b:[f64;3])->f64{a.into_iter().zip(b).map(|(x,y)|(x-y).powi(2)).sum::<f64>().sqrt()}
#[derive(Debug,Clone,PartialEq)]pub struct Placement{pub index:i64,pub pos:[f64;3],pub yaw:f64,pub target:u32,pub rot:Option<[f64;4]>}
pub fn decode(payload:&[u8])->io::Result<Placement>{
 fn parse(p:&[u8],fixed:bool)->Option<Placement>{let mut r=Reader::new(p);if r.array::<1>().ok()?[0]>1{return None;}let index=if fixed{i32::from_le_bytes(r.array().ok()?) as i64}else{r.integer().ok()?};let mut pos=[0.;3];for n in &mut pos{*n=r.f32().ok()? as f64;}let mut q=[0.;4];for n in &mut q{*n=r.f32().ok()? as f64;}let target=if fixed{u32::from_le_bytes(r.array().ok()?)}else{u32::try_from(r.uint().ok()?).ok()?};if fixed{let _=r.array::<4>().ok()?;}else{let _=r.integer().ok()?;}r.done().ok()?;let norm=q.iter().map(|v|v*v).sum::<f64>().sqrt();if pos.iter().any(|n|n.abs()>=100000.){return None;}Some(Placement{index,pos,yaw:(2.*q[1].atan2(q[3])).to_degrees().rem_euclid(360.),target,rot:(norm>1e-6).then(||q.map(|v|v/norm))})}
 parse(payload,false).or_else(||parse(payload,true)).ok_or_else(||bad("invalid placement packet"))
}
#[derive(Clone,Serialize,Deserialize)]struct Piece{#[serde(default="default_skin")]skin:i32,#[serde(default="default_tier")]tier:u8,#[serde(skip)]last_upgrade:Option<f64>,#[serde(default,skip_serializing_if="Option::is_none")]health:Option<f64>,index:usize,owner:String,pos:[f64;3],yaw:f64,#[serde(default)]rot:Option<[f64;4]>,#[serde(default)]opened:bool,#[serde(default)]lock:Option<crate::special::LockState>,#[serde(skip)]last_toggle:Option<f64>}
#[derive(Default)]pub struct Buildings{pieces:BTreeMap<u32,Piece>,removed_floors:Vec<Piece>,sent:HashMap<u32,f64>}
impl Buildings{
 fn insert(&mut self,w:&mut World,p:Piece)->io::Result<u32>{if self.pieces.len()>=10000||p.index>=NAMES.len()||!(1..=4).contains(&p.tier)||p.owner.is_empty()||p.owner.len()>64||!p.owner.bytes().all(|b|b.is_ascii_hexdigit())||p.pos.iter().any(|x|!x.is_finite()||x.abs()>2000.)||!p.yaw.is_finite(){return Err(bad("invalid piece"));}let mut e=Entity::new(Arc::from("piece"),Arc::from(prefab(p.index)),p.pos,tier_hp(p.index,p.tier));e.grade=p.tier-1;e.skin=p.skin.max(-1);e.yaw=p.yaw;e.rot=p.rot;if let Some(h)=p.health{if !h.is_finite()||h<=0.{return Err(bad("invalid saved piece health"));}e.health=h.min(e.max_health);}let id=w.insert(e)?;self.pieces.insert(id,p);Ok(id)}
 pub fn door(&self,id:u32)->Option<bool>{self.pieces.get(&id).filter(|p|((11..=13).contains(&p.index)||p.index==15)).map(|p|p.opened)}
 pub fn door_owner(&self,id:u32,a:&str)->bool{self.pieces.get(&id).is_some_and(|p|((11..=13).contains(&p.index)||p.index==15)&&p.owner==a)}
 pub fn door_reach(&self,id:u32,pos:[f64;3])->bool{self.pieces.get(&id).is_some_and(|p|((11..=13).contains(&p.index)||p.index==15)&&dist(p.pos,pos)<=8.)}
 pub fn door_allowed(&self,id:u32,a:&str)->bool{self.pieces.get(&id).is_some_and(|p|p.lock.as_ref().is_none_or(|l|l.allowed(a)))}
 pub fn keypad(&self,id:u32,a:&str)->bool{self.pieces.get(&id).and_then(|p|p.lock.as_ref()).is_some_and(|l|l.keypad(a))}
 pub fn lock_visual(&self,id:u32)->Option<(bool,bool)>{self.pieces.get(&id)?.lock.as_ref().map(crate::special::LockState::visual)}
 pub fn keylock(&mut self,id:u32,a:&str,slots:&mut crafting::Slots)->io::Result<bool>{let p=self.pieces.get_mut(&id).filter(|p|/*LOCKALL*/(11..=15).contains(&p.index)).ok_or_else(||bad("not door"))?;crate::special::change_lock(&mut p.lock,Some(&p.owner),a,slots)}
 pub fn enter_code(&mut self,id:u32,a:&str,code:&str)->io::Result<()>{let p=self.pieces.get_mut(&id).ok_or_else(||bad("not door"))?;crate::special::code_lock(&mut p.lock,a,code)}
 /*DOORAUTO*/pub fn auto_close_doors(&mut self,now:f64)->Vec<u32>{let mut out=Vec::new();for (&id,p) in self.pieces.iter_mut(){if !((11..=13).contains(&p.index)||p.index==15)||!p.opened{continue;}match p.last_toggle{None=>{p.last_toggle=Some(now);}Some(t)=>{if now-t>=10.{p.opened=false;p.last_toggle=Some(now);out.push(id);}}}}out} pub fn toggle_door(&mut self,id:u32,a:&str,now:f64)->Option<bool>{if !self.door_allowed(id,a){return None;}let p=self.pieces.get_mut(&id)?;if !((11..=13).contains(&p.index)||p.index==15)||p.last_toggle.is_some_and(|t|now-t<0.35){return None;}p.last_toggle=Some(now);p.opened=!p.opened;Some(p.opened)}
 /// Python srv_3.decay_tick: 0.25% max HP/minute, 4x recovery with upkeep.
 /// Applies to migrated structural pieces. Deployable spill requires its own port.
 pub fn decay(&mut self,w:&mut World,special:&crate::special::Special)->Vec<u32>{let mut changed=Vec::new();let mut dead=Vec::new();let step=0.0025/6.;let near=|a:[f64;3],b:[f64;3],r:f64|(a[0]-b[0]).hypot(a[2]-b[2])<r;let cups:Vec<_>=special.boxes.iter().filter_map(|(&id,b)|{(b.panel=="cupboard").then(||w.get(id).map(|e|(e.position,special.cup_states.get(&id).is_some_and(|s|s.0>0)))).flatten()}).collect();let loot:Vec<_>=special.boxes.iter().filter_map(|(&id,b)|{(!b.slots.is_empty()&&!special.natural(id)).then(||w.get(id).map(|e|e.position)).flatten()}).collect();/*BLDHEAL3*/{let cb:Vec<u32>=special.boxes.iter().filter(|(_,b)|b.panel=="cupboard").map(|(&i,_)|i).collect();for id in cb{if !special.cup_states.get(&id).is_some_and(|s|s.0>0){continue;}if let Some(e)=w.get_mut(id){if e.health>0.&&e.health<e.max_health{let o=e.health;e.health=(o+10./60.).min(e.max_health);if e.health.floor()!=o.floor(){changed.push(id);}}}}}
/*BLDHEAL2*/let sup:std::collections::HashSet<u32>={let mut ids=Vec::new();let mut nodes=Vec::new();for (&id,p) in &self.pieces{if w.get(id).is_none(){continue;}ids.push(id);nodes.push(crate::stability::Node{index:p.index,pos:p.pos});}let sv=crate::stability::solve(&nodes,&crate::stability::Params::from_env());ids.into_iter().zip(sv.into_iter()).filter(|(_,v)|*v>0.).map(|(i,_)|i).collect()};let fnd:Vec<[f64;3]>=self.pieces.values().filter(|q|q.index<2).map(|q|q.pos).collect();let linked=|pos:[f64;3]|->bool{cups.iter().any(|(x,paid)|*paid&&fnd.iter().any(|f|near(*x,*f,6.))&&near(*x,pos,60.))};
for (&id,p) in &mut self.pieces{let Some(e)=w.get_mut(id)else{continue;};let door=((11..=13).contains(&p.index)||p.index==15);if door&&!(sup.contains(&id)&&linked(p.pos)&&e.health<e.max_health)&&(cups.iter().any(|(x,_)|near(*x,p.pos,30.))||loot.iter().any(|x|near(*x,p.pos,20.))){continue;}let old=e.health;if cups.iter().any(|(x,paid)|*paid&&near(*x,p.pos,30.)){/*BLDHEAL*/if sup.contains(&id)&&linked(p.pos){e.health=(old+10./60.).min(e.max_health);}else{e.health=(old-e.max_health*step).max(0.);}}else{e.health=(old-e.max_health*step*if door{0.2}else{1.}).max(0.);}if e.health!=old{if e.health<=0.{dead.push(id);}else{p.health=Some(e.health);let last=self.sent.get(&id).copied().unwrap_or(old);if (last-e.health).abs()>=e.max_health*0.01{self.sent.insert(id,e.health);changed.push(id);}}}}let mut points=Vec::new();for id in dead{if let Some(p)=self.pieces.remove(&id){points.push(p.pos);self.record_removed_floor(p);}w.remove(id);}if !points.is_empty(){self.collapse_unsupported(w,&points);}changed.retain(|id|w.get(*id).is_some());changed}
 /// SOLO srv_2.collapse_unsupported: structural neighbours within 3.6 m, rooted at foundations.
 /// Remove disconnected construction within 20 m of a removed piece. Batch decay removals.
 pub fn collapse_unsupported(&mut self,w:&mut World,near:&[[f64;3]])->Vec<u32>{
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
 fn collapse_unsupported_legacy(&mut self,w:&mut World,near:&[[f64;3]])->Vec<u32>{
  if near.is_empty(){return Vec::new();}
  const LINK:f64=3.6;const RADIUS:f64=20.;
  let cell=|p:[f64;3]|p.map(|x|(x/LINK).floor() as i32);
  let mut grid:HashMap<[i32;3],Vec<u32>>=HashMap::new();
  let mut supported=HashSet::new();let mut queue=Vec::new();
  for (&id,p) in &self.pieces{if p.index>=14||w.get(id).is_none(){continue;}
   grid.entry(cell(p.pos)).or_default().push(id);
   if p.index<=1{supported.insert(id);queue.push(id);}
  }
  while let Some(id)=queue.pop(){let pos=self.pieces[&id].pos;let [x,y,z]=cell(pos);
   for dx in -1..=1{for dy in -1..=1{for dz in -1..=1{
    if let Some(ids)=grid.get(&[x+dx,y+dy,z+dz]){for &other in ids{
     if !supported.contains(&other)&&dist(pos,self.pieces[&other].pos)<LINK{supported.insert(other);queue.push(other);}
    }}
   }}}
  }
  let removed:Vec<_>=self.pieces.iter().filter_map(|(&id,p)|
   (p.index<14&&w.get(id).is_some()&&!supported.contains(&id)&&near.iter().any(|&q|dist(p.pos,q)<RADIUS)).then_some(id)).collect();
  for &id in &removed{w.remove(id);if let Some(p)=self.pieces.remove(&id){self.record_removed_floor(p);}}removed
 }
 fn record_removed_floor(&mut self,p:Piece){if matches!(p.index,0..=3|7..=9){self.removed_floors.push(p);}}
 /// Exact vertical ray through exported construction geometry. Conservative offsets
 /// account for the object pivot and ordinary contact at a floor edge.
 fn contact_height(p:&Piece,geometry:&crate::native_collision::NativeGeometry,pos:[f64;3],up:f64,down:f64)->Option<f64>{
  if !matches!(p.index,0..=3|7..=9){return None;}
  let from=[pos[0],pos[1]+up,pos[2]];let to=[pos[0],pos[1]-down,pos[2]];
  geometry.surface_hit_rot(&prefab(p.index),p.pos,p.yaw,p.rot,1.,from,to).map(|t|from[1]-(up+down)*t)
 }
 pub fn native_support(&self,w:&World,geometry:&crate::native_collision::NativeGeometry,pos:[f64;3])->bool{
  w.nearby_pieces(pos).unwrap_or_default().iter().any(|id|self.pieces.get(id).is_some_and(|p|Self::contact_height(p,geometry,pos,0.22,0.85).is_some()))
 }
 /// Destroy deployables only when a known supporting construction was removed,
 /// and no terrain, static platform or remaining construction supports them.
 /// Reuse the existing destruction/loot path and retry if a loot container cannot be allocated.
 pub fn collapse_deployables(&mut self,w:&mut World,special:&mut crate::special::Special,geometry:&crate::native_collision::NativeGeometry,now:f64,ground:impl Fn([f64;3])->Option<f64>)->Vec<crate::world::Entity>{
  let removed=std::mem::take(&mut self.removed_floors);if removed.is_empty(){return Vec::new();}
  let samples=|p:[f64;3]|[[p[0],p[1],p[2]],[p[0]-0.24,p[1],p[2]],[p[0]+0.24,p[1],p[2]],[p[0],p[1],p[2]-0.24],[p[0],p[1],p[2]+0.24]];
  let ids:Vec<_>=special.boxes.iter().filter_map(|(&id,b)|{
   if !matches!(b.panel,"furnace"|"workbench"|"loot"|"bigloot"|"anvil"|"cupboard"|"shop"|"sleepingbag"|"campfire"|"fireworks"|"turret"|"guntrap"|"snowmachine")||!special.owned_deployable(id){return None;}
   let e=w.get(id)?;if matches!(e.kind.as_ref(),"mining_quarry"|"copter"|"buggy"){return None;}
   let points=samples(e.position);
   let affected=removed.iter().any(|p|points.iter().any(|&q|Self::contact_height(p,geometry,q,0.30,0.90).is_some()));
   if !affected{return None;}
   let g=ground(e.position).filter(|h|h.is_finite())?;
   if points.iter().any(|&q|ground(q).is_some_and(|h|h>=q[1]-0.85&&h<=q[1]+0.35)||self.native_support(w,geometry,q)){return None;}
   let lower=w.nearby_pieces(e.position).unwrap_or_default().iter().filter_map(|id|Self::contact_height(self.pieces.get(id)?,geometry,e.position,0.22,2000.)).filter(|h|*h<e.position[1]-0.85).max_by(f64::total_cmp).map_or(g,|h|h.max(g));
   Some((id,lower))
  }).collect();
  let mut dead=Vec::new();let mut retry=false;
  for (id,y) in ids{let Some(e)=w.get(id).cloned()else{continue;};let pos=e.position;let drop=[pos[0],y+0.12,pos[2]];
   if w.relocate(id,drop).is_err(){retry=true;continue;}
   match special.damage_deployable(w,id,e.health.max(1.),now){Ok(true)=>dead.push(e),_=>{let _=w.relocate(id,pos);retry=true;}}
  }
  if retry{self.removed_floors=removed;}dead
 }
 /// STAB: конструкции в радиусе `radius` (по горизонтали) от любой из точек — узлы для решателя.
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
 pub fn damage_piece(&mut self,w:&mut World,id:u32,damage:f64)->io::Result<bool>{
  if !damage.is_finite()||damage<=0.{return Err(bad("invalid damage"));}let p=self.pieces.get_mut(&id).ok_or_else(||bad("unknown piece"))?;let e=w.get_mut(id).ok_or_else(||bad("unknown entity"))?;
  if damage<e.health{e.health-=damage;p.health=Some(e.health);return Ok(false);}let pos=p.pos;let structural=p.index<14;w.remove(id);if let Some(p)=self.pieces.remove(&id){self.record_removed_floor(p);}if structural{self.collapse_unsupported(w,&[pos]);}Ok(true)
 }
 pub fn snapshot(&self)->serde_json::Value{serde_json::to_value(self.pieces.values().collect::<Vec<_>>()).expect("valid pieces")}
 pub fn restore(&mut self,w:&mut World,v:&serde_json::Value)->io::Result<()>{let ps:Vec<Piece>=serde_json::from_value(v.clone()).map_err(io::Error::other)?;if ps.len()>10000||!self.pieces.is_empty(){return Err(bad("piece limit"));}for p in ps{self.insert(w,p)?;}Ok(())}
 /// Resolve loot support with the real exported collider, not approximate prefab height.
 pub fn loot_floor_below(&self,w:&World,geometry:&crate::native_collision::NativeGeometry,pos:[f64;3],terrain:f64)->Option<f64>{
  let down=(pos[1]-terrain).max(0.)+2.;
  w.nearby_pieces(pos).ok()?.iter().filter_map(|id|Self::contact_height(self.pieces.get(id)?,geometry,pos,0.65,down)).filter(|h|*h>=terrain-0.05).max_by(f64::total_cmp)
 }
 pub fn physics_crosses(&self,w:&World,geometry:&crate::native_collision::NativeGeometry,a:[f64;3],b:[f64;3])->bool{
  w.pieces_on_segment(a,b).unwrap_or_default().into_iter().any(|id|{let Some(p)=self.pieces.get(&id)else{return false;};if p.opened&&matches!(p.index,11..=13|15){return false;}let Some(e)=w.get(id)else{return false;};geometry.surface_hit_rot(&e.prefab,e.position,e.yaw,e.rot,e.scale,a,b).is_some_and(|t|t>0.00001&&t<=1.)})
 }
 pub fn floor_below(&self,w:&World,pos:[f64;3])->Option<f64>{w.nearby_pieces(pos).ok()?.iter().filter_map(|id|floor_height(self.pieces.get(id)?,pos)).max_by(f64::total_cmp)}
 pub fn supports(&self,w:&World,pos:[f64;3])->bool{w.nearby_pieces(pos).unwrap_or_default().iter().any(|id|self.pieces.get(id).is_some_and(|p|{let dy=pos[1]-p.pos[1];let (a,b)=local(p,pos);match p.index{0|1=>(-0.3..=0.9).contains(&dy)&&a.abs()<=1.65&&b.abs()<=1.65,2|3=>(2.55..=3.65).contains(&dy)&&a.abs()<=1.65&&b.abs()<=1.65,7..=9=>(-0.3..=3.6).contains(&dy)&&a.abs()<=1.65&&b.abs()<=1.65,_=>false}}))}
 /// Movement-only native geometry. No approximate solid or open/recently toggled door is used.
 pub fn movement_blocked(&self,w:&World,geometry:&crate::native_collision::NativeGeometry,entries:&mut crate::native_collision::Entries,from:[f64;3],to:[f64;3],now:f64)->bool{
  let Ok(ids)=w.pieces_on_segment(from,to)else{entries.clear();return false;};entries.retain_ids(&ids);
  for id in ids{let Some(p)=self.pieces.get(&id)else{entries.forget(id);continue;};let Some(e)=w.get(id)else{continue;};if ((11..=13).contains(&p.index)||p.index==15)&&(p.opened||p.last_toggle.is_some_and(|t|now-t<1.5)){entries.forget(id);continue;}
   if geometry.check(id,&e.prefab,e.position,e.yaw,e.rot,e.scale,from,to,entries){return true;}}
  false
 }
 pub fn surface_hit(&self,w:&World,geometry:&crate::native_collision::NativeGeometry,from:[f64;3],to:[f64;3])->Option<f64>{
  self.surface_target(w,geometry,from,to).map(|(t,_)|t)
 }
 pub fn surface_target(&self,w:&World,geometry:&crate::native_collision::NativeGeometry,from:[f64;3],to:[f64;3])->Option<(f64,u32)>{w.pieces_on_segment(from,to).ok()?.into_iter().filter_map(|id|{let p=self.pieces.get(&id)?;if ((11..=13).contains(&p.index)||p.index==15)&&p.opened{return None;}let e=w.get(id)?;geometry.surface_hit_rot(&e.prefab,e.position,e.yaw,e.rot,e.scale,from,to).map(|t|(t,id))}).min_by(|a,b|a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)))}
 pub fn splash_surface(&self,w:&World,geometry:&crate::native_collision::NativeGeometry,id:u32,point:[f64;3])->Option<[f64;3]>{let p=self.pieces.get(&id)?;let e=w.get(id)?;if ((11..=13).contains(&p.index)||p.index==15)&&p.opened{return None;}geometry.closest_point(&e.prefab,e.position,e.yaw,e.rot,e.scale,point)}
 pub fn blocked(&self,w:&World,from:[f64;3],to:[f64;3])->bool{self.blocked_except(w,from,to,None)}
 pub fn blocked_except(&self,w:&World,from:[f64;3],to:[f64;3],ignore:Option<u32>)->bool{let mid=std::array::from_fn(|i|(from[i]+to[i])/2.);w.nearby_pieces(mid).unwrap_or_default().iter().any(|id|Some(*id)!=ignore&&self.pieces.get(id).is_some_and(|p|{if p.index!=4&&(!((11..=13).contains(&p.index)||p.index==15)||p.opened){return false;}let(a,b)=local(p,from);let(c,d)=local(p,to);if b.abs()<0.14{return false;}let dy=to[1]+0.65-p.pos[1];if !(-0.05..3.).contains(&dy)|| (d-b).abs()<1e-8{return false;}let t=-b/(d-b);(0.0..=1.).contains(&t)&&(a+(c-a)*t).abs()<1.48}))}/*BOOMWALL*/pub fn blast_blocked(&self,w:&World,from:[f64;3],to:[f64;3],ignore:Option<u32>)->bool{let mid=std::array::from_fn(|i|(from[i]+to[i])/2.);w.nearby_pieces(mid).unwrap_or_default().iter().any(|id|Some(*id)!=ignore&&self.pieces.get(id).is_some_and(|p|{if p.index!=4&&(!((11..=13).contains(&p.index)||p.index==15)||p.opened){return false;}let(a,b)=local(p,from);let(c,d)=local(p,to);if b.abs()<0.14&&(d.abs()<0.14||b.signum()==d.signum()){return false;}let dy=to[1]+0.65-p.pos[1];if !(-0.05..3.).contains(&dy)|| (d-b).abs()<1e-8{return false;}let t=-b/(d-b);(0.0..=1.).contains(&t)&&(a+(c-a)*t).abs()<1.48}))}
}
fn prefab(i:usize)->String{format!("Resources/{}/{}.prefab",if i>=14{"deployable"}else{"construction"},NAMES[i])}
fn floor_height(p:&Piece,pos:[f64;3])->Option<f64>{let(a,b)=local(p,pos);let h=p.pos[1]+match p.index{0|1=>0.45,2|3=>2.8,_=>return None};(a.abs()<1.30&&b.abs()<1.30&&h<=pos[1]+0.12).then_some(h)}
fn local(p:&Piece,pos:[f64;3])->(f64,f64){let x=pos[0]-p.pos[0];let z=pos[2]-p.pos[2];let a=p.yaw.to_radians();(x*a.cos()-z*a.sin(),x*a.sin()+z*a.cos())}
impl Game{
 // DEV chat placement: free structural pieces; deployables consume a matching inventory item.
 pub fn dev_place(&mut self,p:&mut Player,owner:&str,name:&str)->io::Result<u32>{
  if p.health<=0.{return Err(bad("player dead"));}let yaw=Self::yaw(p);let a=yaw.to_radians();let mut pos=p.position;pos[0]+=a.sin()*3.;pos[2]+=a.cos()*3.;let ground=self.terrain.height(pos[0],pos[2]).ok_or_else(||bad("terrain"))?;pos[1]=pos[1].max(ground-0.25);
  if !self.special.can_build(&self.world,pos,owner){return Err(bad("foreign cupboard"));}
  if let Some(index)=NAMES[..10].iter().position(|n|*n==name){if self.buildings.pieces.values().any(|q|q.index==index&&dist(q.pos,pos)<0.3){return Err(bad("duplicate piece"));}return self.buildings.insert(&mut self.world,Piece{skin:-1,tier:1,last_upgrade:None,health:None,index,owner:owner.into(),pos,yaw,rot:None,opened:false,lock:None,last_toggle:None});}
  let slot=p.slots.iter().find(|(i,it)|**i<30&&it.name==name).map(|(&i,_)|i).ok_or_else(||bad("item not in inventory"))?;let skin=p.slots[&slot].skin.max(-1);
  let station=match name{"workbench"=>Some("workbench"),"storage.box"=>Some("storage_box"),"storage.box.large"=>Some("storage_box_large"),"mining.quarry"=>Some("mining_quarry"),"furnace"=>Some("furnace"),"campfire"=>Some("campfire"),/*CAULD1*/"cauldron"=>Some("cauldron"),"anvil"=>Some("anvil"),"cupboard.tool"=>Some("cupboard"),"vending.machine"=>Some("vending_machine"),"fireworks"=>Some("fireworks"),"turret"=>Some("turret"),"guntrap"=>Some("guntrap"),"snow.machine"=>Some("snow_machine"),"sleeping.bag"=>Some("sleeping_bag"),"buggy"=>Some("buggy"),"copter"=>Some("copter"),"christmas.tree"=>Some("xmas_tree"),"christmas.lights"=>Some("xmas_lights"),"snowman"=>Some("snowman"),"scarecrow"=>Some("scarecrow"),"candles"=>Some("candles"),_=>None};
  if station==Some("cupboard")&&self.special.boxes.iter().any(|(&id,b)|b.panel=="cupboard"&&self.world.get(id).is_some_and(|e|dist(e.position,pos)<30.)){return Err(bad("cupboard already nearby"));}
  let id=if let Some(kind)=station{self.special.spawn_owned(&mut self.world,kind,pos,yaw,owner)?}else{let index=match name{"wooden.door"=>11,"door.metal"=>12,"door.armored"=>13,"window.wood"=>10,"high.wooden.wall"=>14,"high.wooden.gates"=>15,_=>return Err(bad("unsupported placeable"))};if self.buildings.pieces.values().any(|q|q.index==index&&dist(q.pos,pos)<0.3){return Err(bad("duplicate piece"));}self.buildings.insert(&mut self.world,Piece{skin,tier:1,last_upgrade:None,health:None,index,owner:owner.into(),pos,yaw,rot:None,opened:false,lock:None,last_toggle:None})?};
  self.world.get_mut(id).unwrap().skin=skin;
  let it=p.slots.get_mut(&slot).unwrap();it.amount-=1;if it.amount==0{p.slots.remove(&slot);}Ok(id)
 }
 pub fn dev_upgrade(&mut self,pos:[f64;3],target:Option<u32>)->io::Result<u32>{let id=self.buildings.pieces.iter().filter(|(id,q)|target.is_none_or(|n|n==**id)&&q.index<7&&dist(q.pos,pos)<10.).min_by(|(_,a),(_,b)|dist(a.pos,pos).total_cmp(&dist(b.pos,pos))).map(|(&id,_)|id).ok_or_else(||bad("no upgradeable piece nearby"))?;let q=self.buildings.pieces.get_mut(&id).unwrap();if q.tier>=4{return Err(bad("maximum tier"));}let e=self.world.get_mut(id).ok_or_else(||bad("missing piece"))?;q.tier+=1;e.grade=q.tier-1;e.max_health=tier_hp(q.index,q.tier);e.health=e.max_health;q.health=Some(e.health);Ok(id)}
 /// STAB: фундамент — корень стабильности, значит не может висеть над землёй.
 fn stab_ground_ok(&self,pos:[f64;3])->bool{
  if !crate::stability::Params::enabled(){return true;}
  let mut low=f64::INFINITY;
  for (dx,dz) in [(0.,0.),(1.4,1.4),(1.4,-1.4),(-1.4,1.4),(-1.4,-1.4)]{
   match self.terrain.height(pos[0]+dx,pos[2]+dz){Some(h)=>low=low.min(h),None=>return true}
  }
  if pos[1]<=low+4.5{return true;}
  self.scene.floor_below(pos).is_some_and(|f|f.is_finite()&&pos[1]-f<=1.5&&pos[1]-f>=-1.5)
 }
 pub fn place_building(&mut self,p:&mut Player,owner:&str,req:Placement)->io::Result<u32>{self.place_building_with_skins(p,owner,req,true)}
 pub fn place_building_with_skins(&mut self,p:&mut Player,owner:&str,mut req:Placement,allow_skin:bool)->io::Result<u32>{
  if p.health<=0.{return Err(bad("player dead"));}if dist(p.position,req.pos)>12.{req.pos=p.position;}
  let ground=self.terrain.height(req.pos[0],req.pos[2]).ok_or_else(||bad("terrain"))?;
  let slot=u8::try_from(p.selected).ok().filter(|s|*s<6).map(|s|s+24).ok_or_else(||bad("select building item"))?;
  let held=p.slots.get(&slot).ok_or_else(||bad("select building item"))?.name.clone();
  if held!="building.plan"{
    let skin=if allow_skin{p.slots[&slot].skin.max(-1)}else{-1};
    // SOLO sess_3.place_piece: preserve the ghost rotation, lift buried deployables.
    req.pos[1]=req.pos[1].max(ground-0.25);
    let station=match held.as_str(){"workbench"=>Some("workbench"),"storage.box"=>Some("storage_box"),"storage.box.large"=>Some("storage_box_large"),"mining.quarry"=>Some("mining_quarry"),"furnace"=>Some("furnace"),"campfire"=>Some("campfire"),/*CAULD1*/"cauldron"=>Some("cauldron"),"anvil"=>Some("anvil"),"cupboard.tool"=>Some("cupboard"),"vending.machine"=>Some("vending_machine"),"fireworks"=>Some("fireworks"),"turret"=>Some("turret"),"guntrap"=>Some("guntrap"),"snow.machine"=>Some("snow_machine"),"sleeping.bag"=>Some("sleeping_bag"),"buggy"=>Some("buggy"),"copter"=>Some("copter"),"christmas.tree"=>Some("xmas_tree"),"christmas.lights"=>Some("xmas_lights"),"snowman"=>Some("snowman"),"scarecrow"=>Some("scarecrow"),"candles"=>Some("candles"),_=>None};
    if !self.special.can_build(&self.world,req.pos,owner){return Err(bad("foreign cupboard"));} if station==Some("cupboard")&&self.special.boxes.iter().any(|(&id,b)|b.panel=="cupboard"&&self.world.get(id).is_some_and(|e|dist(e.position,req.pos)<30.)){return Err(bad("cupboard already nearby"));} let id=if let Some(kind)=station{let id=self.special.spawn_owned(&mut self.world,kind,req.pos,req.yaw,owner)?;self.world.get_mut(id).unwrap().rot=req.rot;id}else{let i=match held.as_str(){"wooden.door"=>11,"door.metal"=>12,"door.armored"=>13,"window.wood"=>10,"high.wooden.wall"=>14,"high.wooden.gates"=>15,_=>return Err(bad("deployable not migrated"))};if self.buildings.pieces.values().any(|x|x.index==i&&dist(x.pos,req.pos)<0.3){return Err(bad("duplicate piece"));}self.buildings.insert(&mut self.world,Piece{skin,tier:1,last_upgrade:None,health:None,index:i,owner:owner.into(),pos:req.pos,yaw:req.yaw,rot:req.rot,opened:false,lock:None,last_toggle:None})?};
    self.world.get_mut(id).unwrap().skin=skin;
    let it=p.slots.get_mut(&slot).unwrap();it.amount-=1;if it.amount==0{p.slots.remove(&slot);}return Ok(id);
  }
  // Match Python: cupboard authorization for structural pieces.
  if !self.special.can_build(&self.world,req.pos,owner){return Err(bad("foreign cupboard"));}
  let i=usize::try_from(req.index).ok().filter(|i|*i<11).ok_or_else(||bad("unknown building index"))?;
  if self.buildings.pieces.len()>=10000||self.buildings.pieces.values().filter(|v|v.owner==owner).count()>=500{return Err(bad("building limit"));}
  let nearby=self.world.nearby_pieces(req.pos)?;
  if nearby.iter().any(|id|self.buildings.pieces.get(id).is_some_and(|x|x.index==i&&dist(x.pos,req.pos)<0.3)){return Err(bad("duplicate piece"));}
  
  if i<2{if !self.stab_ground_ok(req.pos){return Err(bad("Фундамент должен стоять на земле"));}}else if i<10{self.buildings.stability_check(&self.world,i,req.pos)?;}
  let mut slots=p.slots.clone();crafting::consume(&mut slots,&BTreeMap::from([("log".into(),COST[i])])).map_err(|_|bad("not enough wood"))?;
  let id=self.buildings.insert(&mut self.world,Piece{skin:-1,tier:1,last_upgrade:None,health:None,index:i,owner:owner.into(),pos:req.pos,yaw:req.yaw,rot:None,opened:false,lock:None,last_toggle:None})?;p.slots=slots;Ok(id)
 }
 pub fn upgrade_building(&mut self,p:&mut Player,owner:&str,id:u32,now:f64)->io::Result<()> {
  let q=self.buildings.pieces.get_mut(&id).ok_or_else(||bad("not construction"))?;
  if !now.is_finite()||p.health<=0.||dist(q.pos,p.position)>6.||p.selected<0||p.slots.get(&(24+p.selected as u8)).is_none_or(|x|x.name!="building.hammer"){return Err(bad("upgrade denied"));}
  if !self.special.can_build(&self.world,q.pos,owner){return Err(bad("foreign cupboard"));}
  if q.last_upgrade.is_some_and(|t|now-t<1.){return Err(bad("upgrade cooldown"));}q.last_upgrade=Some(now);
  if q.index>=10||(7..=9).contains(&q.index)||q.tier>=4{return Err(bad("not upgradeable"));}
  let e=self.world.get_mut(id).ok_or_else(||bad("missing piece"))?;
  let mut slots=p.slots.clone();let name=match q.tier{1=>"stone",2=>"metal.fragment",_=>"hq.metal"};let cnt:u32=if q.tier>=3{25}else{50};crafting::consume(&mut slots,&BTreeMap::from([(name.into(),cnt)])).map_err(|_|bad("not enough resources"))?;
  q.tier+=1;e.grade=q.tier-1;e.max_health=tier_hp(q.index,q.tier);e.health=e.max_health;q.health=Some(e.health);p.slots=slots;Ok(())
 }
 pub fn repair_building(&mut self,p:&mut Player,owner:&str,id:u32)->io::Result<()> {let q=self.buildings.pieces.get_mut(&id).ok_or_else(||bad("not construction"))?;if q.owner!=owner||p.health<=0.||dist(q.pos,p.position)>6.||!(0..6).contains(&p.selected)||p.slots.get(&(24+p.selected as u8)).is_none_or(|x|x.name!="building.hammer")||!self.special.can_build(&self.world,q.pos,owner)||q.lock.as_ref().is_some_and(|l|!l.allowed(owner)){return Err(bad("repair denied"));}let e=self.world.get_mut(id).ok_or_else(||bad("missing piece"))?;if e.health>=e.max_health{return Err(bad("already full health"));}let name=match q.tier{1=>"log",2=>"stone",3=>"metal.fragment",_=>"hq.metal"};let mut slots=p.slots.clone();crafting::consume(&mut slots,&BTreeMap::from([(name.into(),10)])).map_err(|_|bad("not enough resources"))?;e.health=(e.health+e.max_health*0.25).min(e.max_health);q.health=Some(e.health);p.slots=slots;Ok(())}
 pub fn pickup_building(&mut self,p:&mut Player,owner:&str,id:u32)->io::Result<String>{
  if !(0..6).contains(&p.selected)||p.slots.get(&(24+p.selected as u8)).is_none_or(|i|i.name!="building.hammer"){return Err(bad("Нужна киянка"));}
  if self.special.boxes.contains_key(&id){return self.special.pickup_deployable(&mut self.world,&self.catalog,p,owner,id);}
  let q=self.buildings.pieces.get(&id).ok_or_else(||bad("Объект не найден"))?;
  let name=match q.index{11=>"wooden.door",12=>"door.metal",13=>"door.armored",15=>"high.wooden.gates",_=>return Err(bad("Эту деталь нельзя поднять"))};
  if q.owner!=owner||dist(q.pos,p.position)>6.||!self.special.can_build(&self.world,q.pos,owner)||q.lock.as_ref().is_some_and(|l|l.visual().1){return Err(bad("Нет доступа или замок закрыт"));}
  let mut next=p.slots.clone();let mut item=self.catalog.item(name,1,q.skin.max(-1)).ok_or_else(||bad("Предмет отсутствует"))?;
  if item.durability>0.{if let Some(e)=self.world.get(id){item.durability=item.durability.min(e.health.max(1.5) as f32);}}
  crate::inventory::give(&mut next,&self.catalog,&item,true).map_err(|_|bad("Нет места в инвентаре"))?;
  if let Some(l)=&q.lock{let item=self.catalog.item(if l.visual().0{"codelock"}else{"keylock"},1,-1).ok_or_else(||bad("Замок отсутствует"))?;crate::inventory::give(&mut next,&self.catalog,&item,true).map_err(|_|bad("Нет места для замка"))?;}
  p.slots=next;self.buildings.pieces.remove(&id);self.world.remove(id);Ok(name.into())
 }
 pub fn remove_building(&mut self,p:&Player,owner:&str,id:u32)->io::Result<()> {let q=self.buildings.pieces.get(&id).ok_or_else(||bad("not construction"))?;if q.owner!=owner||dist(q.pos,p.position)>6.||p.selected<0||p.slots.get(&(24+p.selected as u8)).is_none_or(|x|x.name!="building.hammer"){return Err(bad("removal denied"));}if !self.special.can_build(&self.world,q.pos,owner){return Err(bad("foreign cupboard"));}let pos=q.pos;self.world.remove(id);if let Some(p)=self.buildings.pieces.remove(&id){self.buildings.record_removed_floor(p);}self.buildings.collapse_unsupported(&mut self.world,&[pos]);Ok(())}
}
#[cfg(test)]mod tests{use super::*;use revoked_core::wire;use std::path::Path;
#[test]fn decode_and_reject(){let mut b=vec![1];b.extend(wire::varint(0));for n in [1f32,2.,3.,0.,0.,0.,1.]{b.extend(n.to_le_bytes());}b.extend(wire::varuint(0));b.extend(wire::varint(-1));assert_eq!(decode(&b).unwrap().pos,[1.,2.,3.]);b.push(0);assert!(decode(&b).is_err());}
#[test]fn placement_atomic_restore(){let root=Path::new(env!("CARGO_MANIFEST_DIR")).join("..");let mut g=Game::open(&root).unwrap();let mut p=g.spawn_local(1,0,0.).unwrap();p.slots.insert(24,g.catalog.item("building.plan",1,-1).unwrap());p.slots.insert(0,g.catalog.item("log",100,-1).unwrap());let pos=p.position;let req=Placement{index:0,pos,yaw:0.,target:0,rot:None};let id=g.place_building(&mut p,"ABC",req.clone()).unwrap();assert_eq!(p.slots[&0].amount,75);assert!(g.place_building(&mut p,"ABC",req).is_err());assert_eq!(p.slots[&0].amount,75);let wire=crate::network_wire::NetworkWire::open(&root.join("01_SURVIVAL_1X_7778")).unwrap();assert!(wire.entity(g.world.get(id).unwrap()).is_ok());let v=g.buildings.snapshot();let mut fresh=Game::open(&root).unwrap();fresh.buildings.restore(&mut fresh.world,&v).unwrap();assert_eq!(fresh.buildings.snapshot(),v);assert!(fresh.buildings.supports(&fresh.world,pos));}
#[test]fn wooden_gate_placement_restore(){let root=Path::new(env!("CARGO_MANIFEST_DIR")).join("..");let mut g=Game::open(&root).unwrap();let mut p=g.spawn_local(1,0,0.).unwrap();p.selected=0;p.slots.insert(24,g.catalog.item("high.wooden.gates",1,-1).unwrap());let pos=p.position;let id=g.place_building(&mut p,"ABC",Placement{index:0,pos,yaw:0.,target:0,rot:None}).unwrap();assert!(!p.slots.contains_key(&24));assert_eq!(g.world.get(id).unwrap().max_health,500.);assert_eq!(g.buildings.door(id),Some(false));assert_eq!(g.buildings.toggle_door(id,"ABC",1.),Some(true));assert!(!g.buildings.damage_piece(&mut g.world,id,200.).unwrap());let w=crate::network_wire::NetworkWire::open(&root.join("01_SURVIVAL_1X_7778")).unwrap();assert!(w.entity_with_lock(g.world.get(id).unwrap(),None,Some(true)).is_ok());let v=g.buildings.snapshot();let mut world=World::new();let mut buildings=Buildings::default();buildings.restore(&mut world,&v).unwrap();assert_eq!(world.get(10000).unwrap().health,300.);assert_eq!(buildings.door(10000),Some(true));}
#[test]fn adjacent_prefab_game_splash(){let root=Path::new(env!("CARGO_MANIFEST_DIR")).join("..");let mut g=Game::open(&root).unwrap();g.world=World::new();g.scene=Default::default();g.buildings=Buildings::default();let wall=add(&mut g.buildings,&mut g.world,4,[0.,0.,0.]);let next=add(&mut g.buildings,&mut g.world,4,[3.,0.,0.]);let foundation=add(&mut g.buildings,&mut g.world,0,[0.,0.,1.]);let far=add(&mut g.buildings,&mut g.world,4,[20.,0.,0.]);let(t,id)=g.buildings.surface_target(&g.world,&g.geometry,[1.1,1.,-2.],[1.1,1.,2.]).unwrap();assert_eq!(id,wall);let pos=[1.1,1.,-2.+4.*t];assert_eq!(g.structure_splash(wall,pos,Some(wall)),Some(200.));assert!(g.structure_splash(next,pos,Some(wall)).unwrap()>0.);assert!(g.structure_splash(foundation,pos,Some(wall)).unwrap()>0.);assert_eq!(g.structure_splash(far,pos,Some(wall)),None);}
fn add(b:&mut Buildings,w:&mut World,index:usize,pos:[f64;3])->u32{b.insert(w,Piece{skin:-1,tier:1,last_upgrade:None,health:None,index,owner:"ABC".into(),pos,yaw:0.,rot:None,opened:false,lock:None,last_toggle:None}).unwrap()}
#[test]fn upgrades_cost_cooldown_and_restore(){let root=Path::new(env!("CARGO_MANIFEST_DIR")).join("..");let mut g=Game::open(&root).unwrap();let mut p=g.spawn_local(1,0,0.).unwrap();p.selected=0;p.slots.insert(24,g.catalog.item("building.hammer",1,-1).unwrap());p.slots.insert(0,g.catalog.item("stone",50,-1).unwrap());p.slots.insert(1,g.catalog.item("metal.fragment",50,-1).unwrap());let id=add(&mut g.buildings,&mut g.world,0,p.position);g.upgrade_building(&mut p,"ABC",id,1.).unwrap();assert_eq!(g.world.get(id).unwrap().max_health,500.);assert!(!p.slots.contains_key(&0));assert!(g.upgrade_building(&mut p,"ABC",id,1.5).is_err());assert_eq!(p.slots[&1].amount,50);g.upgrade_building(&mut p,"ABC",id,2.).unwrap();assert_eq!(g.world.get(id).unwrap().max_health,875.);assert!(g.upgrade_building(&mut p,"ABC",id,3.).is_err());let v=g.buildings.snapshot();let mut w=World::new();let mut b=Buildings::default();b.restore(&mut w,&v).unwrap();assert_eq!(w.get(10000).unwrap().grade,2);assert_eq!(w.get(10000).unwrap().health,875.);let wire=crate::network_wire::NetworkWire::open(&root.join("01_SURVIVAL_1X_7778")).unwrap();assert_eq!(wire.piece_grade(w.get(10000).unwrap(),true).unwrap().len(),2);}
#[test]fn collapse_chain_only_near_removed_foundation(){let mut b=Buildings::default();let mut w=World::new();let root=add(&mut b,&mut w,0,[0.,0.,0.]);let wall=add(&mut b,&mut w,4,[0.,3.,0.]);let floor=add(&mut b,&mut w,2,[0.,6.,0.]);let other=add(&mut b,&mut w,1,[10.,0.,0.]);let safe=add(&mut b,&mut w,4,[10.,3.,0.]);let far=add(&mut b,&mut w,4,[30.,3.,0.]);let deploy=add(&mut b,&mut w,14,[1.,0.,0.]);w.remove(root);b.pieces.remove(&root);assert_eq!(b.collapse_unsupported(&mut w,&[[0.,0.,0.]]),vec![wall,floor]);for id in [other,safe,far,deploy]{assert!(w.get(id).is_some());}assert_eq!(b.snapshot().as_array().unwrap().len(),4);}
#[test]fn alternate_foundation_keeps_chain(){let mut b=Buildings::default();let mut w=World::new();let root=add(&mut b,&mut w,0,[-3.,0.,0.]);let wall=add(&mut b,&mut w,4,[0.,1.,0.]);let other=add(&mut b,&mut w,1,[3.,0.,0.]);w.remove(root);b.pieces.remove(&root);assert!(b.collapse_unsupported(&mut w,&[[-3.,0.,0.]]).is_empty());assert!(w.get(wall).is_some());assert!(w.get(other).is_some());}
#[test]fn decay_collapse_removes_unsupported_survivor(){let root=Path::new(env!("CARGO_MANIFEST_DIR")).join("..");let g=Game::open(&root).unwrap();let mut b=Buildings::default();let mut w=World::new();let root=add(&mut b,&mut w,0,[0.,0.,0.]);let wall=add(&mut b,&mut w,4,[0.,3.,0.]);w.get_mut(root).unwrap().health=0.01;assert!(b.decay(&mut w,&g.special).is_empty());assert!(w.get(root).is_none());assert!(w.get(wall).is_none());assert!(b.pieces.is_empty());}
}

#[cfg(test)]mod deployable_tests{use super::*;use std::path::Path;
fn foundation(g:&mut Game,pos:[f64;3])->u32{g.buildings.insert(&mut g.world,Piece{skin:-1,tier:1,last_upgrade:None,health:None,index:0,owner:"ABC".into(),pos,yaw:0.,rot:None,opened:false,lock:None,last_toggle:None}).unwrap()}
#[test]fn destroys_box_and_preserves_loot(){let root=Path::new(env!("CARGO_MANIFEST_DIR")).join("..");let mut g=Game::open(&root).unwrap();let id=foundation(&mut g,[0.,10.,0.]);let boxid=g.special.spawn_owned(&mut g.world,"storage_box",[0.,10.45,0.],0.,"ABC").unwrap();g.special.boxes.get_mut(&boxid).unwrap().slots.insert(0,g.catalog.item("log",5,-1).unwrap());g.buildings.damage_piece(&mut g.world,id,999.).unwrap();let dead=g.buildings.collapse_deployables(&mut g.world,&mut g.special,&g.geometry,10.,|_|Some(0.));assert_eq!(dead.iter().map(|e|e.id).collect::<Vec<_>>(),vec![boxid]);assert!(g.world.get(boxid).is_none());assert!(!g.special.boxes.contains_key(&boxid));let loot=g.special.boxes.iter().find(|(_,b)|b.panel=="playerloot").unwrap();assert_eq!(loot.1.slots[&0].amount,5);assert_eq!(g.world.get(*loot.0).unwrap().position[1],0.12);assert!(g.buildings.collapse_deployables(&mut g.world,&mut g.special,&g.geometry,11.,|_|Some(0.)).is_empty());}
#[test]fn remaining_floor_preserves_box(){let root=Path::new(env!("CARGO_MANIFEST_DIR")).join("..");let mut g=Game::open(&root).unwrap();let id=foundation(&mut g,[0.,10.,0.]);foundation(&mut g,[0.1,10.,0.]);let boxid=g.special.spawn_owned(&mut g.world,"storage_box",[0.,10.45,0.],0.,"ABC").unwrap();g.buildings.damage_piece(&mut g.world,id,999.).unwrap();assert!(g.buildings.collapse_deployables(&mut g.world,&mut g.special,&g.geometry,10.,|_|Some(0.)).is_empty());assert_eq!(g.world.get(boxid).unwrap().position[1],10.45);}
#[test]fn decay_destroys_multiple_types_but_not_grounded(){let root=Path::new(env!("CARGO_MANIFEST_DIR")).join("..");let mut g=Game::open(&root).unwrap();let id=foundation(&mut g,[0.,10.,0.]);let mut ids=vec![];for (i,kind) in ["furnace","workbench","cupboard","sleeping_bag","storage_box_large"].iter().enumerate(){ids.push(g.special.spawn_owned(&mut g.world,kind,[0.,10.45,(i as f64-2.)*0.5],0.,"ABC").unwrap());}let safe=g.special.spawn_owned(&mut g.world,"storage_box",[0.,0.1,0.],0.,"ABC").unwrap();g.world.get_mut(id).unwrap().health=0.0001;g.buildings.decay(&mut g.world,&g.special);let dead=g.buildings.collapse_deployables(&mut g.world,&mut g.special,&g.geometry,10.,|_|Some(0.));assert_eq!(dead.len(),ids.len());for id in ids{assert!(g.world.get(id).is_none());}assert!(g.world.get(safe).is_some());}

}

#[cfg(test)]mod plan_override_tests{use super::*;#[test]fn aliases_and_bounds(){assert_eq!(plan_piece("wall").unwrap(),Some(4));assert_eq!(plan_piece("WINDOW").unwrap(),Some(6));assert_eq!(plan_piece("floor_triangle").unwrap(),Some(3));assert_eq!(plan_piece("auto").unwrap(),None);assert!(plan_piece("door_metal").is_err());assert!(plan_piece("nonsense").is_err());assert_eq!(plan_piece_name(Some(4)),"wall_wood");}}

#[cfg(test)]mod world_damage_tests{use super::*;#[test]fn piece_damage_persists_and_destroys(){let mut w=World::new();let mut b=Buildings::default();let id=b.insert(&mut w,Piece{skin:-1,tier:1,last_upgrade:None,health:None,index:0,owner:"ABC".into(),pos:[0.;3],yaw:0.,rot:None,opened:false,lock:None,last_toggle:None}).unwrap();let hp=w.get(id).unwrap().health;assert!(!b.damage_piece(&mut w,id,1.).unwrap());let mut w2=World::new();let mut b2=Buildings::default();b2.restore(&mut w2,&b.snapshot()).unwrap();assert_eq!(w2.get(id).unwrap().health,hp-1.);assert!(b.damage_piece(&mut w,id,hp).unwrap());assert!(w.get(id).is_none());assert_eq!(w.take_removed_pieces().len(),1);assert!(b.damage_piece(&mut w,id,1.).is_err());}}

#[cfg(test)]mod pickup_parity_tests{use super::*;#[test]fn hammer_pickup_owns_and_preserves_inventory(){let root=std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");let mut g=Game::open(&root).unwrap();let mut p=g.spawn_local(1,0,0.).unwrap();p.slots.clear();p.selected=0;p.slots.insert(24,g.catalog.item("building.hammer",1,-1).unwrap());let id=g.special.spawn_owned(&mut g.world,"storage_box_large",p.position,0.,"A").unwrap();assert!(g.pickup_building(&mut p,"B",id).is_err());g.special.boxes.get_mut(&id).unwrap().slots.insert(0,g.catalog.item("log",5,-1).unwrap());assert!(g.pickup_building(&mut p,"A",id).is_err());g.special.boxes.get_mut(&id).unwrap().slots.clear();assert_eq!(g.pickup_building(&mut p,"A",id).unwrap(),"storage.box.large");assert!(g.world.get(id).is_none());assert!(g.pickup_building(&mut p,"A",id).is_err());assert_eq!(p.slots.values().filter(|i|i.name=="storage.box.large").count(),1);}}

#[cfg(test)]mod skin_port_tests{
 use super::*;use std::path::Path;
 fn game()->Game{Game::open(&Path::new(env!("CARGO_MANIFEST_DIR")).join("..")).unwrap()}
 #[test]fn skin_door_roundtrip_and_pickup(){let mut g=game();let mut p=g.spawn_local(1,0,0.).unwrap();p.selected=0;p.slots.insert(24,g.catalog.item("wooden.door",1,7).unwrap());let pos=p.position;let req=Placement{index:0,pos,yaw:0.,target:0,rot:None};let id=g.place_building(&mut p,"ABC",req).unwrap();assert_eq!(g.world.get(id).unwrap().skin,7);let n=crate::network_wire::NetworkWire::open(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../01_SURVIVAL_1X_7778")).unwrap();let e=g.world.get(id).unwrap();let a=n.entity_with_lock(e,None,Some(false)).unwrap();let mut plain=e.clone();plain.skin=-1;assert_ne!(a,n.entity_with_lock(&plain,None,Some(false)).unwrap());assert_ne!(n.piece_health(e).unwrap(),n.piece_health(&plain).unwrap());assert!(!g.buildings.damage_piece(&mut g.world,id,1.).unwrap());let v=g.buildings.snapshot();let mut b=Buildings::default();let mut w=World::new();b.restore(&mut w,&v).unwrap();assert_eq!(w.get(10000).unwrap().skin,7);p.slots.insert(24,g.catalog.item("building.hammer",1,-1).unwrap());g.pickup_building(&mut p,"ABC",id).unwrap();assert!(p.slots.values().any(|i|i.name=="wooden.door"&&i.skin==7));}
 #[test]fn skin_station_roundtrip_and_pickup(){let mut g=game();let mut p=g.spawn_local(1,0,0.).unwrap();p.selected=0;p.slots.insert(24,g.catalog.item("storage.box",1,8).unwrap());let pos=p.position;let req=Placement{index:0,pos,yaw:0.,target:0,rot:None};let id=g.place_building(&mut p,"ABC",req).unwrap();assert_eq!(g.world.get(id).unwrap().skin,8);let v=g.special.snapshot(&g.world,0.);assert!(v.as_array().unwrap().iter().any(|r|r["skin"]==8));let mut fresh=game();fresh.special.restore(&mut fresh.world,&fresh.catalog,&v).unwrap();assert!(fresh.special.boxes.keys().any(|id|fresh.world.get(*id).is_some_and(|e|e.skin==8)));p.slots.insert(24,g.catalog.item("building.hammer",1,-1).unwrap());g.pickup_building(&mut p,"ABC",id).unwrap();assert!(p.slots.values().any(|i|i.name=="storage.box"&&i.skin==8));}
 #[test]fn skin_denied_and_legacy_save(){let mut g=game();let mut p=g.spawn_local(1,0,0.).unwrap();p.selected=0;p.slots.insert(24,g.catalog.item("wooden.door",1,9).unwrap());let pos=p.position;let id=g.place_building_with_skins(&mut p,"ABC",Placement{index:0,pos,yaw:0.,target:0,rot:None},false).unwrap();assert_eq!(g.world.get(id).unwrap().skin,-1);let mut v=g.buildings.snapshot();for x in v.as_array_mut().unwrap(){x.as_object_mut().unwrap().remove("skin");}let mut b=Buildings::default();let mut w=World::new();b.restore(&mut w,&v).unwrap();assert_eq!(w.get(10000).unwrap().skin,-1);}
}

#[cfg(test)]mod loot_floor_regression{use super::*;
 #[test]fn raised_foundation_and_upper_floor_use_real_surface(){let root=std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");let geometry=crate::native_collision::NativeGeometry::open(&root.join("01_SURVIVAL_1X_7778/collider_geometry_apk.json")).unwrap();let mut w=World::new();let mut b=Buildings::default();for(index,pos)in [(0,[0.,2.,0.]),(2,[0.,5.,0.]),(3,[10.,4.,0.])]{b.insert(&mut w,Piece{skin:-1,tier:1,last_upgrade:None,health:None,index,owner:"ABC".into(),pos,yaw:0.,rot:None,opened:false,lock:None,last_toggle:None}).unwrap();}let h=b.loot_floor_below(&w,&geometry,[1.40,2.1,0.],0.).unwrap();assert!((h-2.05).abs()<0.04,"{h}");let h=b.loot_floor_below(&w,&geometry,[0.,5.1,0.],0.).unwrap();assert!((h-5.05).abs()<0.04,"{h}");let h=b.loot_floor_below(&w,&geometry,[10.,4.1,-1.8],0.).unwrap();assert!((h-4.05).abs()<0.04,"{h}");assert!(b.loot_floor_below(&w,&geometry,[11.4,4.1,-2.5],0.).is_none());}
}

#[cfg(test)]mod bag_spawn_regression{use super::*;
 #[test]fn dead_loot_stays_above_foundation_edge_and_preserves_items(){let root=std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");let mut g=Game::open(&root).unwrap();let mut p=g.spawn_local(1,0,0.).unwrap();let h=g.terrain.height(p.position[0],p.position[2]).unwrap();let base=[p.position[0],h+3.,p.position[2]];g.buildings.insert(&mut g.world,Piece{skin:-1,tier:2,last_upgrade:None,health:None,index:0,owner:"ABC".into(),pos:base,yaw:0.,rot:None,opened:false,lock:None,last_toggle:None}).unwrap();p.position=[base[0]+1.40,base[1]+0.1,base[2]];p.health=0.;let slots=p.slots.clone();let id=g.drop_dead_loot(&mut p,"Test",1.).unwrap().unwrap();assert!(g.world.get(id).unwrap().position[1]>=base[1]+0.25);assert_eq!(g.special.boxes[&id].slots,slots);assert!(p.slots.is_empty());assert!(g.drop_dead_loot(&mut p,"Test",2.).unwrap().is_none());}
}

#[cfg(test)]mod vehicle_sweep_regression{use super::*;
 #[test]fn sweep_over_long_segment_wall_and_floor(){let root=std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");let geometry=crate::native_collision::NativeGeometry::open(&root.join("01_SURVIVAL_1X_7778/collider_geometry_apk.json")).unwrap();let mut w=World::new();let mut b=Buildings::default();for(index,pos)in [(4,[-14.,5.,0.]),(2,[10.,6.,0.])]{b.insert(&mut w,Piece{skin:-1,tier:1,last_upgrade:None,health:None,index,owner:"ABC".into(),pos,yaw:0.,rot:None,opened:false,lock:None,last_toggle:None}).unwrap();}assert!(b.physics_crosses(&w,&geometry,[-14.,6.,-25.],[-14.,6.,25.]));assert!(b.physics_crosses(&w,&geometry,[-14.,6.,25.],[-14.,6.,-25.]));assert!(b.physics_crosses(&w,&geometry,[10.,10.,0.],[10.,2.,0.]));assert!(!b.physics_crosses(&w,&geometry,[10.,10.,5.],[10.,2.,5.]));}
 #[test]fn bag_anchor_after_support_loss_preserves_identity_and_inventory(){let root=std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");let mut g=Game::open(&root).unwrap();let mut p=g.spawn_local(1,0,0.).unwrap();let h=g.terrain.height(p.position[0],p.position[2]).unwrap();let base=[p.position[0],h+6.,p.position[2]];let floor=g.buildings.insert(&mut g.world,Piece{skin:-1,tier:1,last_upgrade:None,health:None,index:2,owner:"ABC".into(),pos:base,yaw:0.,rot:None,opened:false,lock:None,last_toggle:None}).unwrap();p.position=[base[0],base[1]+0.1,base[2]];p.health=0.;let slots=p.slots.clone();let id=g.drop_dead_loot(&mut p,"Test",1.).unwrap().unwrap();let before=g.world.get(id).unwrap().position;g.world.remove(floor);g.buildings.pieces.remove(&floor);let after=g.backpack_anchor(before).unwrap();assert!(after[1]<before[1]-1.);g.world.relocate(id,after).unwrap();assert_eq!(g.special.boxes[&id].slots,slots);assert_eq!(g.world.get(id).unwrap().id,id);assert_eq!(g.backpack_anchor(after).unwrap(),after);assert!(g.special.accessible(&g.world,id,after));}
}
