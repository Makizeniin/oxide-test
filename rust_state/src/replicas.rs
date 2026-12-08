//! Per-connection bookkeeping, independent of network serialization.
//! Commit only after the ordered network batch was accepted. Never reuse a
//! plan after changing the authoritative world or replacing the connection.
use crate::world::World;
use std::{collections::BTreeSet,io};
#[derive(Debug,Clone,Copy,PartialEq,Eq)]pub enum Change {Spawn(u32),Hide(u32),Destroy(u32)}
#[derive(Debug,Default)]pub struct Replicas {visible:BTreeSet<u32>,revision:u64}
#[derive(Debug)]pub struct Plan {revision:u64,changes:Vec<Change>,next:BTreeSet<u32>}
impl Plan {pub fn changes(&self)->&[Change]{&self.changes}}
impl Replicas {
 pub fn forget(&mut self,id:u32){if self.visible.remove(&id){self.revision=self.revision.saturating_add(1);}}
 pub fn contains(&self,id:u32)->bool{self.visible.contains(&id)}
 pub fn plan(&self,world:&World,position:[f64;3],stable:&BTreeSet<u32>,budget:usize)->io::Result<Plan>{
  self.plan_excluding(world,position,stable,budget,&BTreeSet::new())
 }
 pub fn plan_excluding(&self,world:&World,position:[f64;3],stable:&BTreeSet<u32>,budget:usize,excluded:&BTreeSet<u32>)->io::Result<Plan>{
  let desired:Vec<_>=world.visible(position)?.into_iter().filter(|id|!excluded.contains(id)).collect();let mut next:BTreeSet<_>=desired.iter().filter(|id|self.visible.contains(*id)).copied().collect();
  for &id in &self.visible {if let Some(e)=world.get(id){if e.health>0.{let r:f64=if matches!(&*e.kind,"piece"|"pickup"|"player_backpack"|"animal"|"crate"|"recycler"){140.}else{90.};let d=(e.position[0]-position[0]).powi(2)+(e.position[2]-position[2]).powi(2);if stable.contains(&id)||d<(r+15.).powi(2){next.insert(id);}}}}
  let mut additions:Vec<_>=desired.into_iter().filter(|id|!self.visible.contains(id)).collect();
  let dist=|id:u32|{let e=world.get(id).unwrap();(e.position[0]-position[0]).powi(2)+(e.position[2]-position[2]).powi(2)};
  additions.sort_unstable_by(|a,b|dist(*a).total_cmp(&dist(*b)).then(a.cmp(b)));additions.truncate(budget);
  next.extend(additions.iter().copied());
  let mut changes:Vec<_>=self.visible.difference(&next).map(|&id|if world.get(id).is_none_or(|e|e.health<=0.||matches!(e.kind.as_ref(),"animal"|"player_backpack")){Change::Destroy(id)}else{Change::Hide(id)}).collect();
  changes.extend(additions.into_iter().map(Change::Spawn));Ok(Plan{revision:self.revision,changes,next})
 }
 pub fn commit(&mut self,plan:Plan)->bool {if self.revision!=plan.revision{return false;}let Some(rev)=self.revision.checked_add(1)else{return false};self.visible=plan.next;self.revision=rev;true}
}
#[cfg(test)]mod tests{use super::*;use crate::world::Entity;use std::sync::Arc;
#[test]fn stable_entity_never_respawned_for_motion(){let mut w=World::new();let id=w.insert(Entity::new(Arc::from("piece"),Arc::from("bag"),[0.;3],100.)).unwrap();let stable=BTreeSet::from([id]);let mut r=Replicas::default();let p=r.plan(&w,[0.;3],&stable,20).unwrap();assert_eq!(p.changes(),&[Change::Spawn(id)]);assert!(r.commit(p));w.relocate(id,[400.,0.,0.]).unwrap();let p=r.plan(&w,[0.;3],&stable,20).unwrap();assert!(p.changes().is_empty());assert!(r.commit(p));let p=r.plan(&w,[400.,0.,0.],&stable,20).unwrap();assert!(p.changes().is_empty());assert!(r.commit(p));w.remove(id);let p=r.plan(&w,[0.;3],&stable,20).unwrap();assert_eq!(p.changes(),&[Change::Destroy(id)]);}
#[test]fn rejected_or_stale_plan_not_committed(){let mut w=World::new();let id=w.insert(Entity::new(Arc::from("tree"),Arc::from("tree"),[0.;3],100.)).unwrap();let mut r=Replicas::default();let empty=BTreeSet::new();let old=r.plan(&w,[0.;3],&empty,1).unwrap();let fresh=r.plan(&w,[0.;3],&empty,1).unwrap();assert_eq!(fresh.changes(),&[Change::Spawn(id)]);assert!(r.commit(fresh));assert!(!r.commit(old));}
}

#[cfg(test)]mod refresh_tests{use super::*;use crate::world::Entity;use std::sync::Arc;#[test]fn forgotten_entity_respawns_once(){let mut w=World::new();let id=w.insert(Entity::new(Arc::from("storage_box"),Arc::from("box"),[0.,8.,0.],100.)).unwrap();let mut r=Replicas::default();let stable=BTreeSet::new();let p=r.plan(&w,[0.;3],&stable,20).unwrap();assert!(r.commit(p));w.relocate(id,[0.;3]).unwrap();r.forget(id);let p=r.plan(&w,[0.;3],&stable,20).unwrap();assert_eq!(p.changes(),&[Change::Spawn(id)]);assert!(r.commit(p));assert!(r.plan(&w,[0.;3],&stable,20).unwrap().changes().is_empty());}}

#[cfg(test)]mod deferred_tests{use super::*;use crate::world::Entity;use std::sync::Arc;#[test]fn mount_refresh_waits_without_duplicate_spawn(){let mut w=World::new();let id=w.insert(Entity::new(Arc::from("piece"),Arc::from("door"),[0.;3],100.)).unwrap();let mut r=Replicas::default();let stable=BTreeSet::new();let plan=r.plan(&w,[0.;3],&stable,32).unwrap();assert!(r.commit(plan));r.forget(id);let plan=r.plan_excluding(&w,[0.;3],&stable,32,&BTreeSet::from([id])).unwrap();assert!(plan.changes().is_empty());assert!(r.commit(plan));let plan=r.plan(&w,[0.;3],&stable,32).unwrap();assert_eq!(plan.changes(),&[Change::Spawn(id)]);assert!(r.commit(plan));assert!(r.plan(&w,[0.;3],&stable,32).unwrap().changes().is_empty());}}

#[cfg(test)]mod backpack_replica_tests{use super::*;use crate::world::Entity;use std::sync::Arc;#[test]fn backpack_destroy_and_reenter_exactly_once(){let mut w=World::new();let id=w.insert(Entity::new(Arc::from("player_backpack"),Arc::from("Resources/objects/Backpack.prefab"),[0.;3],1.)).unwrap();let mut r=Replicas::default();let empty=BTreeSet::new();for _ in 0..8{let p=r.plan(&w,[0.;3],&empty,20).unwrap();assert_eq!(p.changes(),&[Change::Spawn(id)]);assert!(r.commit(p));let p=r.plan(&w,[0.;3],&empty,20).unwrap();assert!(p.changes().is_empty());assert!(r.commit(p));let p=r.plan(&w,[200.,0.,0.],&empty,20).unwrap();assert_eq!(p.changes(),&[Change::Destroy(id)]);assert!(r.commit(p));assert_eq!(w.len(),1);} }}
