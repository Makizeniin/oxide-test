//! Public kits from the SOLO Python config.
use crate::{inventory::{self,Catalog},gameplay::Player};
use std::{collections::BTreeMap,io};
use serde::{Serialize,Deserialize};
#[derive(Default,Serialize,Deserialize)]pub struct Kits(BTreeMap<String,BTreeMap<String,u64>>);
const SCRAP:&[(&str,u32)]=&[("scrap",600)];
const HOME:&[(&str,u32)]=&[("log",1000),("stone",700),("metal.fragment",200),("cupboard.tool",1),("storage.box.large",2),("furnace",2)];
const PVP:&[(&str,u32)]=&[("hq.metal",20),("metal.fragment",300),("gun.powder",300)];
fn spec(name:&str)->Option<(u64,&'static [(&'static str,u32)])>{match name{"scrap"=>Some((5400,SCRAP)),"home"=>Some((7200,HOME)),"pvp"=>Some((7200,PVP)),_=>None}}
impl Kits{
 pub fn redeem(&mut self,p:&mut Player,cat:&Catalog,account:&str,name:&str,now:u64)->io::Result<String>{
  let name=name.to_ascii_lowercase();let Some((cd,items))=spec(&name)else{return Ok("Киты: /kit scrap (600, 90 мин), /kit home (2 ч), /kit pvp (2 ч)".into())};
  let key=crate::store::key(&account.to_ascii_uppercase());
  if let Some(last)=self.0.get(&key).and_then(|v|v.get(&name)){let left=last.saturating_add(cd).saturating_sub(now);if left>0{return Ok(format!("Кит {name} доступен через {} ч {} мин {} с",left/3600,left%3600/60,left%60));}}
  let mut next=p.slots.clone();for &(n,a) in items{let item=cat.item(n,a,-1).ok_or_else(||io::Error::other("Не найден предмет кита"))?;if inventory::give(&mut next,cat,&item,true).is_err(){return Ok("Освободите место в инвентаре. Кит не потрачен.".into());}}
  p.slots=next;self.0.entry(key).or_default().insert(name.clone(),now);Ok(format!("Кит {name} получен: {}",items.iter().map(|(n,a)|format!("{n} x{a}")).collect::<Vec<_>>().join(", ")))
 }
}
#[cfg(test)]mod tests{use super::*;use crate::gameplay::Game;#[test]fn original_kits_and_persistence(){let root=std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");let g=Game::open(&root).unwrap();let mut p=g.spawn_local(1,0,0.).unwrap();let mut k=Kits::default();assert!(k.redeem(&mut p,&g.catalog,"ABC","scrap",100).unwrap().contains("получен"));let before=p.slots.clone();let mut k:Kits=serde_json::from_value(serde_json::to_value(k).unwrap()).unwrap();assert!(k.redeem(&mut p,&g.catalog,"abc","scrap",101).unwrap().contains("через"));assert_eq!(p.slots,before);assert!(k.redeem(&mut p,&g.catalog,"ABC","home",101).unwrap().contains("получен"));assert!(k.redeem(&mut p,&g.catalog,"ABC","pvp",101).unwrap().contains("получен"));assert!(k.redeem(&mut p,&g.catalog,"ABC","scrap",5500).unwrap().contains("получен"));}
#[test]fn full_inventory_does_not_consume_kit(){let root=std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");let g=Game::open(&root).unwrap();let mut p=g.spawn_local(1,0,0.).unwrap();for i in 0..30{p.slots.insert(i,g.catalog.item("wooden.spear",1,-1).unwrap());}let mut k=Kits::default();let before=p.slots.clone();assert!(k.redeem(&mut p,&g.catalog,"A","home",1).unwrap().contains("не потрачен"));assert_eq!(before,p.slots);p.slots.clear();assert!(k.redeem(&mut p,&g.catalog,"A","home",2).unwrap().contains("получен"));}}
