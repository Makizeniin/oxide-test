//! Snapshot-only AOI and animal visibility jobs; no mutable world state.
use std::collections::HashMap;
#[derive(Clone,Copy,Debug)]pub struct Entity{pub id:u64,pub important:bool,pub x:f64,pub z:f64}
#[derive(Clone,Copy,Debug)]pub struct Request{pub session:u64,pub x:f64,pub z:f64,pub important_radius:f64,pub resource_radius:f64,pub limit:usize}
pub type Visible=Vec<(u64,Vec<(f64,u64)>)>;
fn cell(v:f64)->i64{(v/100.).floor() as i64}
pub fn visibility_batch(entities:&[Entity],requests:&[Request])->Option<Visible>{
    let mut grid:HashMap<(i64,i64),Vec<Entity>>=HashMap::new();
    for e in entities{if !e.x.is_finite()||!e.z.is_finite()||e.x.abs()>1e9||e.z.abs()>1e9{return None;}grid.entry((cell(e.x),cell(e.z))).or_default().push(*e);}
    let mut out=Vec::with_capacity(requests.len());
    for r in requests{
        if ![r.x,r.z,r.important_radius,r.resource_radius].iter().all(|v|v.is_finite())||r.x.abs()>1e9||r.z.abs()>1e9||r.important_radius<0.||r.resource_radius<0.||r.important_radius.max(r.resource_radius)>10000.{return None;}
        let reach=(r.important_radius.max(r.resource_radius)/100.).ceil() as i64;let cx=cell(r.x);let cz=cell(r.z);let mut a=Vec::new();let mut b=Vec::new();
        for gx in cx-reach..=cx+reach{for gz in cz-reach..=cz+reach{if let Some(es)=grid.get(&(gx,gz)){for e in es{let d=(e.x-r.x).powi(2)+(e.z-r.z).powi(2);if e.important{if d<r.important_radius.powi(2){a.push((d,e.id));}}else if d<r.resource_radius.powi(2){b.push((d,e.id));}}}}}
        if b.len()>r.limit{b.sort_by(|x,y|x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));b.truncate(r.limit);}a.extend(b);out.push((r.session,a));
    }Some(out)
}
pub fn animal_despawn_batch(animals:&[(u64,[f64;3])],players:&[[f64;3]],max_dist_sq:f64)->Vec<u64>{animals.iter().filter(|(_,a)|players.iter().all(|p|(a[0]-p[0]).powi(2)+(a[1]-p[1]).powi(2)+(a[2]-p[2]).powi(2)>max_dist_sq)).map(|(id,_)|*id).collect()}
