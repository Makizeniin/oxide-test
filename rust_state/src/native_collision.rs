//! Conservative movement validation against the APK-exported native solids.
//! Geometry and prefab identity are checked; no enclosing AABB is treated as a mesh.
use serde::Deserialize;
use std::{collections::BTreeMap,io,path::Path};
type V=[f64;3];
#[derive(Clone,Deserialize)]struct Bounds {min:V,max:V}
#[derive(Deserialize)]#[serde(tag="type",rename_all="lowercase")]
enum Solid {Box {min:V,max:V},Mesh {vertices:Vec<V>,indices:Vec<usize>,bounds:Bounds}}
#[derive(Deserialize)]struct Prefab {solid:Vec<Solid>}
#[derive(Deserialize)]struct Export {prefabs:BTreeMap<String,Prefab>}
#[derive(Default)]pub struct NativeGeometry {prefabs:BTreeMap<String,Prefab>}
// Approach is retained only while the root/body sample remains in the same solid bounds.
#[derive(Default)]pub struct Entries(BTreeMap<(u32,usize,usize),i8>);
impl Entries {pub fn clear(&mut self){self.0.clear();} pub fn retain_ids(&mut self,ids:&[u32]){self.0.retain(|(id,_,_),_|ids.binary_search(id).is_ok());} pub fn forget(&mut self,id:u32){self.0.retain(|(n,_,_),_|*n!=id);}}
fn sub(a:V,b:V)->V{std::array::from_fn(|i|a[i]-b[i])}
fn dot(a:V,b:V)->f64{(0..3).map(|i|a[i]*b[i]).sum()}
fn cross(a:V,b:V)->V{[a[1]*b[2]-a[2]*b[1],a[2]*b[0]-a[0]*b[2],a[0]*b[1]-a[1]*b[0]]}
fn lerp(a:V,b:V,t:f64)->V{std::array::from_fn(|i|a[i]+(b[i]-a[i])*t)}
fn inside(p:V,lo:V,hi:V)->bool{(0..3).all(|i|p[i]>=lo[i]&&p[i]<=hi[i])}
fn sweep(a:V,b:V,lo:V,hi:V)->Option<(f64,f64)>{let(mut enter,mut exit)=(0f64,1f64);for i in 0..3{let d=b[i]-a[i];if d.abs()<1e-9{if a[i]<lo[i]||a[i]>hi[i]{return None;}}else{let x=(lo[i]-a[i])/d;let y=(hi[i]-a[i])/d;enter=enter.max(x.min(y));exit=exit.min(x.max(y));if exit<enter{return None;}}}Some((enter,exit))}
impl Solid {
 fn bounds(&self)->(V,V){match self{Self::Box{min,max}=>(*min,*max),Self::Mesh{bounds,..}=>(bounds.min,bounds.max)}}
 fn valid(&self)->bool{let(lo,hi)=self.bounds();(0..3).all(|i|lo[i].is_finite()&&hi[i].is_finite()&&lo[i]<hi[i]&&lo[i].abs()<100.&&hi[i].abs()<100.)&&match self{Self::Box{..}=>true,Self::Mesh{vertices,indices,..}=>!vertices.is_empty()&&vertices.len()<100_000&&indices.len()%3==0&&indices.len()<300_000&&indices.iter().all(|&i|i<vertices.len())&&vertices.iter().flatten().all(|v|v.is_finite())}}
 fn hits(&self,a:V,b:V)->Vec<f64>{let Self::Mesh{vertices,indices,..}=self else{return vec![];};let d=sub(b,a);let mut hits=Vec::new();for tri in indices.chunks_exact(3){let v=vertices[tri[0]];let e1=sub(vertices[tri[1]],v);let e2=sub(vertices[tri[2]],v);let p=cross(d,e2);let det=dot(e1,p);if det.abs()<1e-9{continue;}let s=sub(a,v);let u=dot(s,p)/det;if !(-1e-7..=1.0000001).contains(&u){continue;}let q=cross(s,e1);let v=dot(d,q)/det;if v< -1e-7||u+v>1.0000001{continue;}let t=dot(e2,q)/det;if t>0.0001&&t<0.9999{hits.push(t);}}hits.sort_unstable_by(f64::total_cmp);hits.dedup_by(|a,b|(*a-*b).abs()<0.0005);hits}
 fn deep(&self,p:V,axis:usize)->bool{let(lo,hi)=self.bounds();let mut margin:[f64;3]=if axis==1{[0.16;3]}else{[0.16,0.24,0.018]};for i in 0..3{margin[i]=margin[i].min((hi[i]-lo[i])*0.31);if p[i]<=lo[i]+margin[i]||p[i]>=hi[i]-margin[i]{return false;}}if matches!(self,Self::Box{..}){return true;}for sign in [-1.,1.]{let mut end=p;end[axis]=if sign<0.{lo[axis]-2.}else{hi[axis]+2.};end[if axis==2{0}else{2}]+=0.000031;let hits=self.hits(p,end);if hits.len()%2!=1||hits[0]*dot(sub(p,end),sub(p,end)).sqrt()<=margin[axis]+0.002{return false;}}true}
 fn crossed(&self,a:V,b:V,axis:usize,approach:Option<i8>)->(bool,Option<i8>){let(lo,hi)=self.bounds();if sweep(a,b,lo,hi).is_none(){return(false,None);}let da=b[axis]-a[axis];if da.abs()<0.001{return(false,approach.filter(|_|inside(b,lo,hi)));}
  // No inferred side for an already embedded player. A real entry is required.
  let mut side=approach.filter(|_|inside(a,lo,hi));if side.is_none(){let face=if a[axis]<=lo[axis]&&da>0.{Some((lo[axis],-1))}else if a[axis]>=hi[axis]&&da<0.{Some((hi[axis],1))}else{None};if let Some((face,s))=face{let t=(face-a[axis])/da;if (0.0..=1.).contains(&t){let p=lerp(a,b,t);if (0..3).filter(|&i|i!=axis).all(|i|p[i]>lo[i]&&p[i]<hi[i]){side=Some(s);}}}}
  // Thin floors: allow ordinary landing on the top; only complete downward traversal.
  let thin_floor=axis==1&&hi[1]-lo[1]<0.35;
  if let Some(s)=side{let mid=(lo[axis]+hi[axis])*0.5;let t=(mid-a[axis])/da;let crosses_mid=(s<0&&da>0.&&a[axis]<=mid&&b[axis]>mid)||(s>0&&da<0.&&a[axis]>=mid&&b[axis]<mid);
   if crosses_mid&&!(thin_floor&&s>0)&&self.deep(lerp(a,b,t),axis){return(true,None);}
   if thin_floor&&s>0&&b[axis]<lo[axis]-0.08{let t=(lo[axis]-a[axis])/da;if (0.0..=1.).contains(&t){let mut p=lerp(a,b,t);p[axis]=mid;if self.deep(p,axis){return(true,None);}}}
   if inside(b,lo,hi){return(false,Some(s));}}
  // Closed mesh: distinct surfaces and genuine interior, never its bounding box.
  if matches!(self,Self::Mesh{..})&&!self.deep(a,axis)&&!self.deep(b,axis){let hits=self.hits(a,b);for pair in hits.chunks_exact(2){if self.deep(lerp(a,b,(pair[0]+pair[1])*0.5),axis){return(true,None);}}}
  (false,None)
 }
}
fn closest_segment(p:V,a:V,b:V)->V{let ab=sub(b,a);let l=dot(ab,ab);if l<1e-18{return a;}lerp(a,b,(dot(sub(p,a),ab)/l).clamp(0.,1.))}
fn closest_triangle(p:V,a:V,b:V,c:V)->V{let ab=sub(b,a);let ac=sub(c,a);let n=cross(ab,ac);let nn=dot(n,n);if nn>1e-18{let h=dot(sub(p,a),n)/nn;let q=std::array::from_fn(|i|p[i]-h*n[i]);if dot(cross(ab,sub(q,a)),n)>=-1e-10&&dot(cross(sub(c,b),sub(q,b)),n)>=-1e-10&&dot(cross(sub(a,c),sub(q,c)),n)>=-1e-10{return q;}}[closest_segment(p,a,b),closest_segment(p,b,c),closest_segment(p,c,a)].into_iter().min_by(|a,b|dot(sub(p,*a),sub(p,*a)).total_cmp(&dot(sub(p,*b),sub(p,*b)))).unwrap()}
fn rotate(v:V,q:[f64;4])->V{let u=[q[0],q[1],q[2]];let t=cross(u,v).map(|x|2.*x);let k=cross(u,t);std::array::from_fn(|i|v[i]+q[3]*t[i]+k[i])}
fn rotation(yaw:f64,rot:Option<[f64;4]>)->[f64;4]{if let Some(q)=rot{let len=q.iter().map(|x|x*x).sum::<f64>().sqrt();if len.is_finite()&&len>1e-8{return q.map(|x|x/len);}}let(s,c)=(yaw.to_radians()*0.5).sin_cos();[0.,s,0.,c]}
fn local(p:V,origin:V,q:[f64;4],scale:f64)->V{rotate(sub(p,origin),[-q[0],-q[1],-q[2],q[3]]).map(|x|x/scale)}
impl NativeGeometry {
 pub fn open(path:&Path)->io::Result<Self>{let raw:Export=serde_json::from_reader(std::io::BufReader::new(std::fs::File::open(path)?)).map_err(io::Error::other)?;if raw.prefabs.is_empty()||raw.prefabs.values().any(|p|p.solid.is_empty()||p.solid.iter().any(|s|!s.valid())){return Err(io::Error::other("invalid APK geometry"));}Ok(Self{prefabs:raw.prefabs})}
 pub fn len(&self)->usize{self.prefabs.len()}
 pub fn surface_hit(&self,prefab:&str,origin:V,yaw:f64,scale:f64,from:V,to:V)->Option<f64>{
  self.surface_hit_rot(prefab,origin,yaw,None,scale,from,to)
 }
 pub fn surface_hit_rot(&self,prefab:&str,origin:V,yaw:f64,rot:Option<[f64;4]>,scale:f64,from:V,to:V)->Option<f64>{
  let p=self.prefabs.get(prefab)?;if !(0.05..=30.).contains(&scale){return None;}
  let q=rotation(yaw,rot);let a=local(from,origin,q,scale);let b=local(to,origin,q,scale);
  p.solid.iter().filter_map(|solid|{let(lo,hi)=solid.bounds();let(enter,_)=sweep(a,b,lo,hi)?;match solid{Solid::Box{..}=>Some(enter),Solid::Mesh{..}=>solid.hits(a,b).into_iter().next()}}).min_by(f64::total_cmp)
 }
 /// Closest point on the exported Unity prefab collider.
 pub fn closest_point(&self,prefab:&str,origin:V,yaw:f64,rot:Option<[f64;4]>,scale:f64,point:V)->Option<V>{let prefab=self.prefabs.get(prefab)?;if !(0.05..=30.).contains(&scale){return None;}let q=rotation(yaw,rot);let p=local(point,origin,q,scale);let mut best:Option<(f64,V)>=None;let mut consider=|x:V|{let d=sub(p,x);let d=dot(d,d);if best.is_none_or(|(old,_)|d<old){best=Some((d,x));}};for solid in &prefab.solid{match solid{Solid::Box{min,max}=>consider(std::array::from_fn(|i|p[i].clamp(min[i],max[i]))),Solid::Mesh{vertices,indices,..}=>{for t in indices.chunks_exact(3){consider(closest_triangle(p,vertices[t[0]],vertices[t[1]],vertices[t[2]]));}}}}best.map(|(_,x)|{let v=rotate(x.map(|v|v*scale),q);std::array::from_fn(|i|origin[i]+v[i])})}
 pub fn check(&self,id:u32,prefab:&str,origin:V,yaw:f64,rot:Option<[f64;4]>,scale:f64,from:V,to:V,entries:&mut Entries)->bool{
  let Some(p)=self.prefabs.get(prefab) else{entries.forget(id);return false;};if prefab.contains("stairs")||rot.is_some_and(|q|q[0].abs()>0.015||q[2].abs()>0.015)||!(0.05..=30.).contains(&scale){entries.forget(id);return false;}
  let horizontal=prefab.contains("foundation")||prefab.contains("floor_")||prefab.contains("roof");let aperture=prefab.contains("doorway_")||prefab.contains("window_");let axis=if horizontal{1}else{2};let(s,c)=yaw.to_radians().sin_cos();let local=|v:V|{let d=sub(v,origin);[(d[0]*c-d[2]*s)/scale,d[1]/scale,(d[0]*s+d[2]*c)/scale]};let a=local(from);let b=local(to);let offsets:&[f64]=if horizontal{&[0.]}else if aperture{&[0.,0.4]}else{&[0.4,0.95,1.35]};
  for (sample,&dy) in offsets.iter().enumerate(){let mut start=a;let mut end=b;start[1]+=dy;end[1]+=dy;for(i,solid)in p.solid.iter().enumerate(){let key=(id,i,sample);let (blocked,next)=solid.crossed(start,end,axis,entries.0.get(&key).copied());if blocked{return true;}if let Some(side)=next{entries.0.insert(key,side);}else{entries.0.remove(&key);}}}false
 }
}
#[cfg(test)]mod tests{use super::*;fn geometry()->NativeGeometry{NativeGeometry::open(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../01_SURVIVAL_1X_7778/collider_geometry_apk.json")).unwrap()}
 fn check(g:&NativeGeometry,p:&str,a:V,b:V,e:&mut Entries)->bool{g.check(1,p,[0.;3],0.,None,1.,a,b,e)}
 #[test]fn loads_export(){assert_eq!(geometry().len(),18);}
 #[test]fn closed_box_bidirectional_and_no_false_landing(){let b=Solid::Box{min:[-1.,0.,-0.1],max:[1.,2.,0.1]};assert!(b.crossed([0.,1.,-1.],[0.,1.,1.],2,None).0);assert!(b.crossed([0.,1.,1.],[0.,1.,-1.],2,None).0);assert!(!b.crossed([1.2,1.,-1.],[1.2,1.,1.],2,None).0);assert!(!b.crossed([0.,1.,0.],[0.,1.,1.],2,None).0);let f=Solid::Box{min:[-1.,0.,-1.],max:[1.,0.2,1.]};assert!(!f.crossed([0.,1.,0.],[0.,0.19,0.],1,None).0);assert!(f.crossed([0.,-1.,0.],[0.,1.,0.],1,None).0);}
 #[test]fn thin_wall_incremental_and_walk_around(){let b=Solid::Box{min:[-1.,0.,-0.1],max:[1.,2.,0.1]};let(r,s)=b.crossed([0.,1.,-0.2],[0.,1.,-0.05],2,None);assert!(!r&&s==Some(-1));assert!(b.crossed([0.,1.,-0.05],[0.,1.,0.02],2,s).0);let(r,s)=b.crossed([0.,1.,-0.05],[1.2,1.,-0.05],2,s);assert!(!r&&s.is_none());}
 #[test]fn actual_wall_blocks_both_directions_and_unknown_is_not_a_wall(){let g=geometry();let p="Resources/construction/wall_wood.prefab";let mut e=Entries::default();assert!(check(&g,p,[0.,0.,-2.],[0.,0.,2.],&mut e));e.clear();assert!(check(&g,p,[0.,0.,2.],[0.,0.,-2.],&mut e));assert!(!check(&g,"unknown",[0.;3],[0.,0.,1.],&mut e));}
}
