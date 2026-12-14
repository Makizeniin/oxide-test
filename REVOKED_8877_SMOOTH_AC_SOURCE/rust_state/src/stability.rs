//! STAB: Rust-style structural stability for wooden construction.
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
 pub fn collapse_enabled()->bool{std::env::var("REVOKED_STAB_COLLAPSE")/*STABON*/.map(|v|v.trim()!="0").unwrap_or(true)}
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
  (Class::Flr,Class::Wall)=>(h<=2.0&&((2.2..=3.7).contains(&dy)||/*STABFIX2*/(-0.8..=1.2).contains(&dy))).then_some(p.v),
  (Class::Wall,Class::Wall)=>(h<=0.8&&(2.2..=3.7).contains(&dy)).then_some(p.v),
  (Class::Wall,Class::Flr)=>(h<=2.0&&(((-0.8..=1.2).contains(&dy))||((2.2..=3.7).contains(&dy))))/*STABFIX1*/.then_some(p.v),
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
