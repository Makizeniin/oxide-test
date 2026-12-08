//! Static box collider checks ported from SOLO static_scene_guard.py.
//! Only verified BoxColliders; unknown meshes and movable gates are excluded.
use revoked_core::terrain::Terrain;
use serde::{Deserialize,Serialize};
use std::{collections::{BTreeMap,BTreeSet},io,path::Path};
const CELL:f64=16.;
#[derive(Deserialize)]struct Anchor{x:f64,z:f64,height:f64}
#[derive(Deserialize)]#[serde(rename_all="camelCase")]struct Atlas{format:String,terrain_anchor_checks:Vec<Anchor>,boxes:Vec<BoxCollider>}
#[derive(Deserialize)]#[serde(rename_all="camelCase")]struct BoxCollider{name:String,center:[f64;3],half_size:[f64;3],origin:[f64;3],inverse:[f64;9],aabb_min:[f64;3],aabb_max:[f64;3]}
#[derive(Default)]pub struct StaticScene{boxes:Vec<BoxCollider>,grid:BTreeMap<(i32,i32),Vec<usize>>,ladders:Vec<BoxCollider>,manual:Vec<Manual>,manual_path:Option<std::path::PathBuf>}
#[derive(Clone,Debug,Serialize,Deserialize)]struct Manual{pos:[f64;3],h:f64,#[serde(default)]r:Option<f64>,#[serde(default)]len:Option<f64>,#[serde(default)]thick:Option<f64>,#[serde(default)]yaw:f64}
impl Manual{
 fn valid(&self)->bool{let size=|v:f64|v.is_finite()&&(0.1..=100.).contains(&v);self.pos.iter().all(|v|v.is_finite()&&v.abs()<=2048.)&&size(self.h)&&self.yaw.is_finite()&&match (self.r,self.len,self.thick){(Some(r),None,None)=>size(r),(None,Some(l),Some(t))=>size(l)&&size(t),_=>false}}
 fn local(&self,p:[f64;3])->[f64;3]{let (sn,cs)=self.yaw.to_radians().sin_cos();let x=p[0]-self.pos[0];let z=p[2]-self.pos[2];[x*cs-z*sn,p[1]-self.pos[1],x*sn+z*cs]}
 fn inside(&self,p:[f64;3])->bool{(0.0..self.h).contains(&p[1])&&if let Some(r)=self.r{p[0]*p[0]+p[2]*p[2]<r*r}else{p[0].abs()<self.thick.unwrap()/2.&&p[2].abs()<self.len.unwrap()/2.}}
 fn crosses(&self,a:[f64;3],b:[f64;3])->bool{let a=self.local(a);let b=self.local(b);if self.inside(a){return false;}let d:[f64;3]=std::array::from_fn(|i|b[i]-a[i]);let(mut lo,mut hi)=(0f64,1f64);let mut slab=|i:usize,min:f64,max:f64|{if d[i].abs()<1e-12{return a[i]>=min&&a[i]<=max;}let x=(min-a[i])/d[i];let y=(max-a[i])/d[i];lo=lo.max(x.min(y));hi=hi.min(x.max(y));hi>lo};if !slab(1,0.,self.h){return false;}if let Some(r)=self.r{let q=d[0]*d[0]+d[2]*d[2];let c=a[0]*a[0]+a[2]*a[2]-r*r;if q<1e-12{return c<0.&&hi>lo;}let t=a[0]*d[0]+a[2]*d[2];let disc=t*t-q*c;if disc<=0.{return false;}lo=lo.max((-t-disc.sqrt())/q);hi=hi.min((-t+disc.sqrt())/q);hi-lo>1e-6}else{slab(0,-self.thick.unwrap()/2.,self.thick.unwrap()/2.)&&slab(2,-self.len.unwrap()/2.,self.len.unwrap()/2.)}}
}
impl BoxCollider{
 fn local(&self,p:[f64;3])->[f64;3]{let d=std::array::from_fn::<_,3,_>(|i|p[i]-self.origin[i]);std::array::from_fn(|i|(0..3).map(|j|self.inverse[i*3+j]*d[j]).sum())}
 fn contains(&self,p:[f64;3])->bool{let u=self.local(p);(0..3).all(|i|(u[i]-self.center[i]).abs()<self.half_size[i]-0.035)}
 fn crosses(&self,a:[f64;3],b:[f64;3])->bool{
  if (0..3).any(|i|a[i].max(b[i])<self.aabb_min[i]-0.005||a[i].min(b[i])>self.aabb_max[i]+0.005){return false;}
  // Allow escape from a pre-existing overlap (spawn or scene mismatch).
  if self.contains(a){return false;}
  let a=self.local(a);let b=self.local(b);let(mut low,mut high)=(0f64,1f64);
  for i in 0..3{let start=a[i]-self.center[i];let d=b[i]-a[i];let h=self.half_size[i]-0.035;if h<=0.{return false;}if d.abs()<1e-12{if start.abs()>h{return false;}continue;}let(x,y)=((-h-start)/d,(h-start)/d);low=low.max(x.min(y));high=high.min(x.max(y));if high<=low{return false;}}
  high-low>0.0001
 }
 fn top_at(&self,p:[f64;3])->Option<f64>{
  let mut low=f64::NEG_INFINITY;let mut high=f64::INFINITY;let a=self.local([p[0],0.,p[2]]);
  for i in 0..3{let k=self.inverse[i*3+1];let lo=self.center[i]-self.half_size[i];let hi=self.center[i]+self.half_size[i];if k.abs()<1e-10{if a[i]<lo||a[i]>hi{return None;}}else{let x=(lo-a[i])/k;let y=(hi-a[i])/k;low=low.max(x.min(y));high=high.min(x.max(y));if low>high{return None;}}}
  (high.is_finite()&&high<=p[1]+0.12).then_some(high)
 }
 fn supports(&self,p:[f64;3])->bool{let normal=(self.inverse[3].powi(2)+self.inverse[4].powi(2)+self.inverse[5].powi(2)).sqrt();if normal<=0.||self.inverse[4].abs()/normal<0.75{return false;}let u=self.local(p);(u[0]-self.center[0]).abs()<=self.half_size[0]+0.30&&(u[2]-self.center[2]).abs()<=self.half_size[2]+0.30&&(-0.30..=0.85).contains(&(u[1]-self.center[1]-self.half_size[1]))}
}
impl StaticScene{
 pub fn open(path:&Path,terrain:&Terrain)->io::Result<Self>{let a:Atlas=serde_json::from_reader(std::io::BufReader::new(std::fs::File::open(path)?)).map_err(io::Error::other)?;
  if a.format!="revoked.apk.world-box-colliders.v1"||a.terrain_anchor_checks.is_empty()||a.terrain_anchor_checks.iter().any(|p|terrain.height(p.x,p.z).is_none_or(|h|(h-p.height).abs()>=0.65)){return Err(io::Error::other("static collider terrain identity mismatch"));}
  let mut scene=Self::default();for b in a.boxes{let n=b.name.to_ascii_lowercase();if n.contains("gate")||n.contains("door")||n.contains("trigger")|| (0..3).any(|i|!b.aabb_min[i].is_finite()||!b.aabb_max[i].is_finite()||b.aabb_max[i]<b.aabb_min[i]||b.aabb_max[i]-b.aabb_min[i]>=70.||b.half_size[i]<=0.){continue;}
   if n.contains("ladder"){scene.ladders.push(b);continue;}let id=scene.boxes.len();for x in (b.aabb_min[0]/CELL).floor() as i32..=(b.aabb_max[0]/CELL).floor() as i32{for z in (b.aabb_min[2]/CELL).floor() as i32..=(b.aabb_max[2]/CELL).floor() as i32{scene.grid.entry((x,z)).or_default().push(id);}}scene.boxes.push(b);
  }Ok(scene)
 }
 fn candidates(&self,a:[f64;3],b:[f64;3])->BTreeSet<usize>{let mut ids=BTreeSet::new();for x in (a[0].min(b[0])/CELL).floor() as i32-1..=(a[0].max(b[0])/CELL).floor() as i32+1{for z in (a[2].min(b[2])/CELL).floor() as i32-1..=(a[2].max(b[2])/CELL).floor() as i32+1{if let Some(v)=self.grid.get(&(x,z)){ids.extend(v);}}}ids}
 pub fn floor_below(&self,p:[f64;3])->Option<f64>{self.candidates(p,p).into_iter().filter_map(|i|{let b=&self.boxes[i];if b.inverse[3].abs()>0.055||b.inverse[5].abs()>0.055{return None;}let v=b.local(p);let y=b.aabb_max[1];((v[0]-b.center[0]).abs()<=(b.half_size[0]-0.05).max(0.01)&&(v[2]-b.center[2]).abs()<=(b.half_size[2]-0.05).max(0.01)&&y<=p[1]+0.12).then_some(y)}).max_by(f64::total_cmp)}
 pub fn physics_floor(&self,p:[f64;3])->Option<f64>{self.candidates(p,p).into_iter().filter_map(|i|self.boxes[i].top_at(p)).max_by(f64::total_cmp)}
 pub fn physics_crosses(&self,a:[f64;3],b:[f64;3])->bool{self.blocks_ray(a,b)||self.manual.iter().any(|m|m.crosses(a,b))}
 pub fn load_manual(&mut self,path:&Path)->io::Result<()>{let values:Vec<Manual>=match std::fs::File::open(path){Ok(f)=>serde_json::from_reader(f).map_err(io::Error::other)?,Err(e) if e.kind()==io::ErrorKind::NotFound=>vec![],Err(e)=>return Err(e)};if values.len()>256||values.iter().any(|v|!v.valid()){return Err(io::Error::other("Invalid manual colliders"));}self.manual=values;self.manual_path=Some(path.into());Ok(())}
 fn commit_manual(&mut self,next:Vec<Manual>)->io::Result<()>{let path=self.manual_path.as_ref().ok_or_else(||io::Error::other("No manual collider path"))?;let mut f=tempfile::NamedTempFile::new_in(path.parent().unwrap_or(Path::new(".")))?;serde_json::to_writer_pretty(f.as_file_mut(),&next).map_err(io::Error::other)?;f.as_file().sync_all()?;f.persist(path).map_err(|e|e.error)?;self.manual=next;Ok(())}
 pub fn add_manual(&mut self,pos:[f64;3],yaw:f64,wall:bool,size:f64,thick:f64,h:f64)->io::Result<usize>{let v=Manual{pos,h,r:(!wall).then_some(size),len:wall.then_some(size),thick:wall.then_some(thick),yaw};if !v.valid()||self.manual.len()>=256{return Err(io::Error::other("Размеры 0.1–100 м, лимит 256"));}let mut next=self.manual.clone();next.push(v);let n=next.len();self.commit_manual(next)?;Ok(n)}
 pub fn remove_manual(&mut self,pos:[f64;3])->io::Result<usize>{let(i,d)=self.manual.iter().enumerate().map(|(i,m)|(i,(0..3).map(|j|(pos[j]-m.pos[j]).powi(2)).sum::<f64>())).min_by(|a,b|a.1.total_cmp(&b.1)).ok_or_else(||io::Error::other("Нет ручных преград"))?;if d>64.{return Err(io::Error::other("Рядом (8 м) нет преград"));}let mut next=self.manual.clone();next.remove(i);self.commit_manual(next)?;Ok(i+1)}
 pub fn describe_manual(&self)->String{format!("Преград: {}; {}",self.manual.len(),self.manual.iter().take(20).enumerate().map(|(i,m)|format!("#{} ({:.0},{:.0}) {}",i+1,m.pos[0],m.pos[2],if let Some(r)=m.r{format!("r={r}")}else{format!("{}x{}",m.len.unwrap(),m.thick.unwrap())})).collect::<Vec<_>>().join("; "))}
 pub fn len(&self)->usize{self.boxes.len()}
 pub fn near_ladder(&self,p:[f64;3])->bool{self.ladders.iter().any(|b|p[0]>=b.aabb_min[0]-0.85&&p[0]<=b.aabb_max[0]+0.85&&p[2]>=b.aabb_min[2]-0.85&&p[2]<=b.aabb_max[2]+0.85&&p[1]>=b.aabb_min[1]-0.8&&p[1]<=b.aabb_max[1]+1.0)}
 pub fn supports(&self,p:[f64;3])->bool{self.candidates(p,p).into_iter().any(|i|self.boxes[i].supports(p))}
 pub fn blocks_ray(&self,a:[f64;3],b:[f64;3])->bool{self.candidates(a,b).into_iter().any(|i|self.boxes[i].crosses(a,b))}
 pub fn blocks_move(&self,old:[f64;3],new:[f64;3])->bool{
  // Test centre at mid-body, not feet on a platform. Avoid rejecting idle frames.
  if (0..3).map(|i|(old[i]-new[i]).powi(2)).sum::<f64>().sqrt()<0.005{return false;}
  [0.20,1.0].into_iter().any(|off|{let a=[old[0],old[1]+off,old[2]];let b=[new[0],new[1]+off,new[2]];self.candidates(a,b).into_iter().any(|i|self.boxes[i].crosses(a,b))||self.manual.iter().any(|m|m.crosses(a,b))})
 }
}
#[cfg(test)]mod tests{use super::*;
 fn unit()->BoxCollider{BoxCollider{name:"box".into(),center:[0.;3],half_size:[1.;3],origin:[0.;3],inverse:[1.,0.,0.,0.,1.,0.,0.,0.,1.],aabb_min:[-1.;3],aabb_max:[1.;3]}}
 #[test]fn bidirectional_and_escape(){let b=unit();assert!(b.crosses([-2.,0.,0.],[2.,0.,0.]));assert!(b.crosses([2.,0.,0.],[-2.,0.,0.]));assert!(!b.crosses([0.;3],[2.,0.,0.]));assert!(!b.crosses([-2.,2.,0.],[2.,2.,0.]));assert!(b.supports([0.,1.3,0.]));}
}

#[cfg(test)]mod manual_tests{use super::*;#[test]fn persistence_and_shape(){let d=tempfile::tempdir().unwrap();let path=d.path().join("colliders.json");let mut s=StaticScene::default();s.load_manual(&path).unwrap();s.add_manual([0.;3],0.,false,2.,0.6,6.).unwrap();assert!(s.blocks_move([-3.,0.,0.],[3.,0.,0.]));assert!(!s.blocks_move([-3.,0.,3.],[3.,0.,3.]));assert!(!s.blocks_move([0.,0.,0.],[3.,0.,0.]));let mut t=StaticScene::default();t.load_manual(&path).unwrap();assert!(t.blocks_move([-3.,0.,0.],[3.,0.,0.]));assert!(t.remove_manual([20.,0.,0.]).is_err());t.remove_manual([0.;3]).unwrap();t.add_manual([0.;3],0.,true,8.,0.6,6.).unwrap();assert!(t.blocks_move([-2.,0.,0.],[2.,0.,0.]));assert!(!t.blocks_move([-2.,0.,6.],[2.,0.,6.]));assert!(t.add_manual([0.;3],0.,false,f64::NAN,0.6,6.).is_err());}}

#[cfg(test)]mod ladder_tests{use super::*;#[test]fn ladder_geometry_is_local(){let mut scene=StaticScene::default();scene.ladders.push(BoxCollider{name:"tower_ladder".into(),center:[0.;3],half_size:[0.3,8.,0.2],origin:[0.;3],inverse:[1.,0.,0.,0.,1.,0.,0.,0.,1.],aabb_min:[-0.3,-8.,-0.2],aabb_max:[0.3,8.,0.2]});assert!(scene.near_ladder([0.5,5.,0.]));assert!(!scene.near_ladder([2.,5.,0.]));assert!(!scene.near_ladder([0.,10.,0.]));}}

#[cfg(test)]mod physics_roof_tests{use super::*;
 #[test]fn tilted_roof_uses_local_surface_not_max_aabb(){let c=0.5f64.sqrt();let b=BoxCollider{name:"roof".into(),center:[0.;3],half_size:[2.,0.1,2.],origin:[0.,5.,0.],inverse:[c,c,0.,-c,c,0.,0.,0.,1.],aabb_min:[-2.,3.,-2.],aabb_max:[2.,7.,2.]};let top=b.top_at([0.,10.,0.]).unwrap();assert!((top-(5.+0.1/c)).abs()<1e-6);assert!(b.top_at([0.,4.,0.]).is_none());assert!(b.top_at([5.,10.,0.]).is_none());assert!(b.crosses([0.,10.,0.],[0.,0.,0.]));}
}
