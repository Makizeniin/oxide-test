//! Authoritative entity registry, spatial index and resource timers.
//! Times are monotonic milliseconds supplied by the caller, never client data.
use serde::Deserialize;
use std::{cmp::Reverse,collections::{BinaryHeap,HashMap,HashSet},fs::File,io::{self,BufReader},path::Path,sync::Arc};

fn invalid(message: impl Into<String>)->io::Error {io::Error::new(io::ErrorKind::InvalidData,message.into())}
fn valid_pos(p:[f64;3])->bool {p.iter().all(|x|x.is_finite() && x.abs()<=1e6)}
type Cell=(i32,i32);
fn cell(p:[f64;3],size:f64)->Cell {((p[0]/size).floor() as i32,(p[2]/size).floor() as i32)}
fn one()->f64 {1.}
fn health()->f64 {100.}
#[derive(Deserialize)] struct Prefab {#[serde(default="health")] health:f64}
#[derive(Deserialize)] struct Resource {kind:String,prefab:String,position:[f64;3],#[serde(default)] yaw:f64,#[serde(default="one")] scale:f64,#[serde(default)] biome:String}
#[derive(Deserialize)] struct ResourceFile {prefabs:HashMap<String,Prefab>,entities:Vec<Resource>}
#[derive(Debug,Clone)] pub struct Entity {
    pub animal_dead:bool,pub grade:u8,pub skin:i32,pub id:u32,pub kind:Arc<str>,pub prefab:Arc<str>,pub position:[f64;3],pub yaw:f64,pub rot:Option<[f64;4]>,pub scale:f64,pub biome:Arc<str>,pub health:f64,pub max_health:f64,
    pub display_name:Option<String>,pub item:Option<revoked_core::crafting::Item>,pub(crate) harvest_fraction:f64,respawn:Option<(u64,u64)>,expiry:Option<(u64,u64)>,
}
impl Entity {pub fn expiry_ms(&self)->Option<u64>{self.expiry.map(|x|x.0)} pub fn new(kind:Arc<str>,prefab:Arc<str>,position:[f64;3],health:f64)->Self {Self{animal_dead:false,grade:0,skin:-1,id:0,kind,prefab,position,yaw:0.,rot:None,scale:1.,biome:Arc::from(""),health,max_health:health,display_name:None,item:None,harvest_fraction:0.,respawn:None,expiry:None}}}
#[derive(Debug,Clone,Copy,PartialEq,Eq,PartialOrd,Ord)] enum Timer {Respawn,Expire}
#[derive(Debug,Clone,Copy,PartialEq,Eq)] pub enum Event {Respawn(u32),Removed(u32)}
#[derive(Default)] pub struct World {entities:HashMap<u32,Entity>,cells:HashMap<Cell,HashSet<u32>>,pieces:HashMap<Cell,HashSet<u32>>,removed_pieces:Vec<Entity>,next_id:u32,seq:u64,timers:BinaryHeap<Reverse<(u64,u64,u32,Timer)>>}
fn unindex(index:&mut HashMap<Cell,HashSet<u32>>,key:Cell,id:u32) {if let Some(bucket)=index.get_mut(&key) {bucket.remove(&id);if bucket.is_empty(){index.remove(&key);}}}
impl World {
    pub fn new()->Self {Self{next_id:10000,..Default::default()}}
    pub fn from_resources(path:&Path)->io::Result<Self> {
        let raw:ResourceFile=serde_json::from_reader(BufReader::new(File::open(path)?)).map_err(io::Error::other)?;
        let mut w=Self::new();let mut strings:HashMap<String,Arc<str>>=HashMap::new();
        fn intern(s:String,m:&mut HashMap<String,Arc<str>>)->Arc<str>{m.entry(s.clone()).or_insert_with(||Arc::from(s)).clone()}
        for r in raw.entities {
            let hp=raw.prefabs.get(&r.prefab).ok_or_else(||invalid(format!("unknown resource prefab {}",r.prefab)))?.health;
            let mut e=Entity::new(intern(r.kind,&mut strings),intern(r.prefab,&mut strings),r.position,hp);
            e.yaw=r.yaw;e.scale=r.scale;e.biome=intern(r.biome,&mut strings);w.insert(e)?;
        }
        Ok(w)
    }
    pub fn len(&self)->usize {self.entities.len()}
    pub fn is_empty(&self)->bool {self.entities.is_empty()}
    pub fn get(&self,id:u32)->Option<&Entity>{self.entities.get(&id)}
    pub(crate) fn get_mut(&mut self,id:u32)->Option<&mut Entity>{self.entities.get_mut(&id)}
    pub fn iter(&self)->impl Iterator<Item=&Entity>{self.entities.values()}
    pub fn insert(&mut self,mut e:Entity)->io::Result<u32>{
        if !valid_pos(e.position)||!e.yaw.is_finite()||!e.scale.is_finite()||e.scale<=0.||!e.health.is_finite()||!e.max_health.is_finite()||e.max_health<=0.||e.health<=0.||e.health>e.max_health{return Err(invalid("invalid entity"));}
        let id=self.next_id.max(10000);self.next_id=id.checked_add(1).ok_or_else(||invalid("entity IDs exhausted"))?;
        e.id=id;e.respawn=None;e.expiry=None;
        self.cells.entry(cell(e.position,100.)).or_default().insert(id);
        if &*e.kind=="piece" {self.pieces.entry(cell(e.position,8.)).or_default().insert(id);}
        self.entities.insert(id,e);Ok(id)
    }
    pub fn orient(&mut self,id:u32,rot:[f64;4])->io::Result<()> {if rot.iter().any(|v|!v.is_finite())||(rot.iter().map(|v|v*v).sum::<f64>()-1.).abs()>0.001{return Err(invalid("vehicle rotation"));}let e=self.get_mut(id).ok_or_else(||invalid("missing entity"))?;let [x,y,z,w]=rot;e.yaw=(2.*(w*y+x*z)).atan2(1.-2.*(y*y+z*z)).to_degrees().rem_euclid(360.);e.rot=Some(rot);Ok(())}
    pub fn relocate(&mut self,id:u32,p:[f64;3])->io::Result<bool>{
        if !valid_pos(p){return Err(invalid("invalid position"));}
        let e=self.entities.get_mut(&id).ok_or_else(||invalid("unknown entity"))?;
        let old=e.position;let a=cell(old,100.);let b=cell(p,100.);e.position=p;
        if a!=b {unindex(&mut self.cells,a,id);self.cells.entry(b).or_default().insert(id);}
        if &*e.kind=="piece" {let a=cell(old,8.);let b=cell(p,8.);if a!=b {unindex(&mut self.pieces,a,id);self.pieces.entry(b).or_default().insert(id);}}
        Ok(a!=b)
    }
    pub fn remove(&mut self,id:u32)->Option<Entity>{let e=self.entities.remove(&id)?;unindex(&mut self.cells,cell(e.position,100.),id);if &*e.kind=="piece"{unindex(&mut self.pieces,cell(e.position,8.),id);self.removed_pieces.push(e.clone());}Some(e)}
    pub fn take_removed_pieces(&mut self)->Vec<Entity>{std::mem::take(&mut self.removed_pieces)}
    fn schedule(&mut self,id:u32,due:u64,kind:Timer)->io::Result<()> {
        let e=self.entities.get_mut(&id).ok_or_else(||invalid("unknown entity"))?;
        self.seq=self.seq.checked_add(1).ok_or_else(||invalid("timer IDs exhausted"))?;
        let tag=(due,self.seq);match kind{Timer::Respawn=>e.respawn=Some(tag),Timer::Expire=>e.expiry=Some(tag)}
        self.timers.push(Reverse((due,self.seq,id,kind)));Ok(())
    }
    pub fn expire_at(&mut self,id:u32,due:u64)->io::Result<()>{self.schedule(id,due,Timer::Expire)}
    pub fn retire_until(&mut self,id:u32,due:u64)->io::Result<()>{self.schedule(id,due,Timer::Respawn)?;self.entities.get_mut(&id).unwrap().health=0.;Ok(())}
    /// Budget includes stale timers; avoids unbounded work in a single tick.
    pub fn tick(&mut self,now:u64,budget:usize)->Vec<Event>{
        let mut out=Vec::new();for _ in 0..budget {
            let Some(&Reverse((due,seq,id,kind)))=self.timers.peek() else {break};if due>now{break;}self.timers.pop();
            let Some(e)=self.entities.get_mut(&id) else {continue};let tag=Some((due,seq));
            match kind {Timer::Respawn if e.respawn==tag=>{e.health=e.max_health;e.harvest_fraction=0.;e.respawn=None;out.push(Event::Respawn(id));},Timer::Expire if e.expiry==tag=>{self.remove(id);out.push(Event::Removed(id));},_=>{}}
        }out
    }
    /// AOI uses original SOLO radii and resource limit; deterministic tie-break by ID.
    pub fn visible(&self,p:[f64;3])->io::Result<Vec<u32>>{
        if !valid_pos(p){return Err(invalid("invalid observer position"));}
        let (xmin,zmin)=cell([p[0]-140.,0.,p[2]-140.],100.);let (xmax,zmax)=cell([p[0]+140.,0.,p[2]+140.],100.);
        let mut important=Vec::new();let mut rest=Vec::new();
        for x in xmin..=xmax {for z in zmin..=zmax {if let Some(ids)=self.cells.get(&(x,z)){for id in ids {let e=&self.entities[id];if e.health<=0.{continue;}let d=(e.position[0]-p[0]).powi(2)+(e.position[2]-p[2]).powi(2);if matches!(&*e.kind,"piece"|"pickup"|"player_backpack"|"animal"|"crate"|"recycler"|"anvil"|"furnace"|"storage_box_large"|"cupboard"|"vending_machine"|"sleeping_bag"|"buggy"|"copter"){if d<140.*140.{important.push((d,*id));}}else if d<90.*90.{rest.push((d,*id));}}}}}
        let sort=|a:&(f64,u32),b:&(f64,u32)|a.0.total_cmp(&b.0).then(a.1.cmp(&b.1));important.sort_unstable_by(sort);if rest.len()>220{rest.select_nth_unstable_by(220,sort);rest.truncate(220);}rest.sort_unstable_by(sort);important.extend(rest);Ok(important.into_iter().map(|(_,id)|id).collect())
    }
    pub fn upkeep_nearby(&self,p:[f64;3])->Vec<&Entity>{let (xmin,zmin)=cell([p[0]-30.,0.,p[2]-30.],100.);let (xmax,zmax)=cell([p[0]+30.,0.,p[2]+30.],100.);let mut out=Vec::new();for x in xmin..=xmax{for z in zmin..=zmax{if let Some(ids)=self.cells.get(&(x,z)){for id in ids{let e=&self.entities[id];if e.health>0.&&(e.position[0]-p[0]).hypot(e.position[2]-p[2])<30.&&e.kind.as_ref()=="piece"{out.push(e);}}}}}out}
    /// Broad phase over the whole bounded movement segment, not just its midpoint.
    pub fn pieces_on_segment(&self,a:[f64;3],b:[f64;3])->io::Result<Vec<u32>>{
        if !valid_pos(a)||!valid_pos(b)||(a[0]-b[0]).abs()>60.||(a[2]-b[2]).abs()>60.{return Err(invalid("invalid movement segment"));}
        let (x0,z0)=cell([a[0].min(b[0])-5.,0.,a[2].min(b[2])-5.],8.);
        let (x1,z1)=cell([a[0].max(b[0])+5.,0.,a[2].max(b[2])+5.],8.);
        let mut ids=Vec::new();for x in x0..=x1{for z in z0..=z1{if let Some(bucket)=self.pieces.get(&(x,z)){ids.extend(bucket.iter().copied().filter(|id|self.entities[id].health>0.));}}}ids.sort_unstable();Ok(ids)
    }
    pub fn nearby_pieces(&self,p:[f64;3])->io::Result<Vec<u32>>{if !valid_pos(p){return Err(invalid("invalid position"));}let (cx,cz)=cell(p,8.);let mut out=Vec::new();for x in cx-1..=cx+1{for z in cz-1..=cz+1{if let Some(ids)=self.pieces.get(&(x,z)){out.extend(ids.iter().copied().filter(|id|self.entities[id].health>0.));}}}out.sort_unstable();Ok(out)}
}
#[cfg(test)] mod tests {use super::*;
fn e(kind:&str,x:f64)->Entity{Entity::new(Arc::from(kind),Arc::from("test"),[x,0.,0.],100.)}
#[test] fn movement_retains_identity(){let mut w=World::new();let id=w.insert(e("piece",-0.1)).unwrap();assert_eq!(w.nearby_pieces([0.,0.,0.]).unwrap(),vec![id]);assert!(w.relocate(id,[201.,0.,0.]).unwrap());assert!(w.visible([0.,0.,0.]).unwrap().is_empty());assert_eq!(w.visible([201.,0.,0.]).unwrap(),vec![id]);assert!(w.nearby_pieces([0.,0.,0.]).unwrap().is_empty());assert_eq!(w.len(),1);}
#[test] fn timers_ignore_old_events(){let mut w=World::new();let id=w.insert(e("tree",0.)).unwrap();w.retire_until(id,10).unwrap();w.retire_until(id,20).unwrap();assert!(w.visible([0.;3]).unwrap().is_empty());assert!(w.tick(10,5).is_empty());assert_eq!(w.tick(20,5),vec![Event::Respawn(id)]);w.expire_at(id,30).unwrap();assert_eq!(w.tick(30,5),vec![Event::Removed(id)]);assert!(w.is_empty());}
#[test] fn limit_and_boundary(){let mut w=World::new();for _ in 0..230{w.insert(e("tree",0.)).unwrap();}let a=w.insert(e("piece",139.9)).unwrap();w.insert(e("piece",140.)).unwrap();assert_eq!(w.visible([0.;3]).unwrap().len(),221);assert_eq!(w.visible([0.;3]).unwrap()[0],a);}
#[test] fn invalid_position_unchanged(){let mut w=World::new();let id=w.insert(e("tree",0.)).unwrap();assert!(w.relocate(id,[f64::NAN,0.,0.]).is_err());assert_eq!(w.get(id).unwrap().position,[0.;3]);}
}
