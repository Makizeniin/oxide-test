//! Inventory slots and recipe catalog, using the original SOLO manifests.
use revoked_core::crafting::{Item, Slots, Recipe, Costs};
use serde::Deserialize;
use std::{collections::BTreeMap, path::Path};
#[derive(Debug, Deserialize)]
pub struct Definition {
    pub id: i32, pub stack: u32, pub category: String,
    pub craftable: bool, pub blueprint: bool, pub duration: f64,
    pub requirements: Costs, pub durability: f32, pub ammo: i32,
}
#[derive(Debug, Deserialize)]
pub struct Catalog { pub items: BTreeMap<String, Definition> }
impl Catalog {
    pub fn load(path: &Path) -> Result<Self, Box<dyn std::error::Error>> {
        let cat: Self = serde_json::from_reader(std::io::BufReader::new(std::fs::File::open(path)?))?;
        if cat.items.is_empty() || cat.items.values().any(|d|d.stack==0 || !d.duration.is_finite() || !d.durability.is_finite()) {return Err("invalid catalog".into());}
        Ok(cat)
    }
    pub fn resolve_item(&self, query: &str) -> Option<&str> {
        let id = query.parse::<i32>().ok();
        self.items.iter().find(|(n,d)| n.eq_ignore_ascii_case(query) || id == Some(d.id)).map(|(n,_)| n.as_str())
    }
    pub fn item_page(&self, query: &str, page: usize) -> String {
        let q=query.to_lowercase();
        let matches:Vec<_>=self.items.iter().filter(|(n,d)|n.to_lowercase().contains(&q)||d.category.to_lowercase().contains(&q)||d.id.to_string()==q).collect();
        let pages=matches.len().div_ceil(12).max(1);let page=page.clamp(1,pages);
        format!("Предметы: {} | {}/{} | {}",matches.len(),page,pages,matches.iter().skip((page-1)*12).take(12).map(|(n,d)|format!("{}:{}",d.id,n)).collect::<Vec<_>>().join(", "))
    }
    pub fn recipe(&self, name: &str) -> Option<Recipe> {
        let d = self.items.get(name)?;
        Some(Recipe{craftable:d.craftable,blueprint:d.blueprint,duration:d.duration,requirements:d.requirements.clone()})
    }
    pub fn item(&self, name: &str, amount: u32, skin: i32) -> Option<Item> {
        if amount == 0 {return None;}
        let d=self.items.get(name)?;
        Some(Item{name:name.into(),amount,skin,durability:d.durability,ammo:d.ammo})
    }
}
#[derive(Debug, PartialEq, Eq)]
pub enum Error { Unknown, Invalid, Full }
/// Original inventory/hotbar slots 0..30. Equipment slots are untouched.
pub fn free_capacity(slots:&Slots, item:&Item, limit:u32)->u64 {
    (0..30).map(|i|match slots.get(&i){None=>u64::from(limit),Some(s) if s.name==item.name && s.skin==item.skin && s.ammo==item.ammo && s.durability==item.durability=>u64::from(limit.saturating_sub(s.amount)),_=>0}).sum()
}
/// Returns remaining quantity and changed slots; all-or-nothing when picking up from the ground.
pub fn give(slots:&mut Slots, catalog:&Catalog, item:&Item, atomic:bool)->Result<(u32,Vec<u8>),Error> {
    let d=catalog.items.get(&item.name).ok_or(Error::Unknown)?;
    if item.amount==0 || d.stack==0 || !item.durability.is_finite() {return Err(Error::Invalid);}
    if atomic && free_capacity(slots,item,d.stack)<u64::from(item.amount) {return Err(Error::Full);}
    let mut left=item.amount;
    let mut changed=Vec::new();
    for i in 0..30 {
        if left==0 {break;}
        if let Some(s)=slots.get_mut(&i) {
            if s.name==item.name && s.skin==item.skin && s.ammo==item.ammo && s.durability==item.durability {
                let n=left.min(d.stack.saturating_sub(s.amount));
                if n>0 {s.amount+=n;left-=n;changed.push(i);}
            }
        }
    }
    for i in 0..30 {
        if left==0 {break;}
        if let std::collections::btree_map::Entry::Vacant(e)=slots.entry(i) {
            let n=left.min(d.stack);let mut s=item.clone();s.amount=n;
            if s.durability<0. && d.durability>0. {s.durability=d.durability;}
            e.insert(s);left-=n;changed.push(i);
        }
    }
    changed.sort_unstable();Ok((left,changed))
}
#[cfg(test)] mod tests {
    use super::*;
    fn cat()->Catalog{serde_json::from_str(r#"{"items":{"log":{"id":0,"stack":10,"category":"Resource","craftable":false,"blueprint":false,"duration":1,"requirements":{},"durability":-1,"ammo":-1}}}"#).unwrap()}
    #[test] fn split_and_merge(){let c=cat();let mut s=Slots::new();let i=c.item("log",23,-1).unwrap();assert_eq!(give(&mut s,&c,&i,true).unwrap(),(0,vec![0,1,2]));assert_eq!(s[&2].amount,3);assert_eq!(give(&mut s,&c,&c.item("log",8,-1).unwrap(),true).unwrap(),(0,vec![2,3]));assert_eq!(s[&2].amount,10);assert_eq!(s[&3].amount,1);}
    #[test] fn no_duplication_on_full(){let c=cat();let mut s=Slots::new();for i in 0..30{s.insert(i,c.item("log",10,-1).unwrap());}let before=s.clone();assert_eq!(give(&mut s,&c,&c.item("log",1,-1).unwrap(),true),Err(Error::Full));assert_eq!(s,before);}
}

/// Convert the Python JSON queue to the native Rust queue without trusting old monotonic deadlines.
pub fn restore_queue(value:&serde_json::Value, catalog:&Catalog, now:f64)->Result<revoked_core::crafting::Queue,Box<dyn std::error::Error>>{
    #[derive(Deserialize)]struct Saved{name:String,amount:u32,skin:i32,duration:u32,remaining:u32}
    let jobs:Vec<Saved>=serde_json::from_value(value.clone())?;
    let jobs=jobs.into_iter().map(|j|revoked_core::crafting::SavedJob{name:j.name,amount:j.amount,skin:j.skin,duration:j.duration,remaining:j.remaining}).collect();
    revoked_core::crafting::Queue::restore(jobs,now,|n|catalog.recipe(n)).map_err(|e|format!("invalid crafting queue: {e:?}").into())
}
pub fn save_queue(q:&revoked_core::crafting::Queue,now:f64)->Result<serde_json::Value,Box<dyn std::error::Error>>{
    let jobs=q.saved(now).map_err(|e|format!("invalid crafting queue: {e:?}"))?;
    Ok(serde_json::Value::Array(jobs.into_iter().map(|j|serde_json::json!({"name":j.name,"amount":j.amount,"skin":j.skin,"duration":j.duration,"remaining":j.remaining,"deadline":0})).collect()))
}
#[cfg(test)]mod integration_tests{
    use super::*;
    #[test]fn original_catalog_and_queue(){let path=Path::new(env!("CARGO_MANIFEST_DIR")).join("../01_SURVIVAL_1X_7778/gameplay_manifest.json");let cat=Catalog::load(&path).unwrap();assert_eq!(cat.items.len(),102);let v=serde_json::json!([{"name":"plank","amount":3,"skin":-1,"duration":1,"remaining":1,"deadline":123456}]);let mut q=restore_queue(&v,&cat,100.).unwrap();assert_eq!(q.jobs()[0].deadline,Some(101.));assert_eq!(save_queue(&q,100.).unwrap()[0]["deadline"],0);assert_eq!(q.tick(101.,1.,|n,a,_|{assert_eq!((n,a),("plank",1));Ok(())}).unwrap(),Some(1));}
}

/// Only personal inventory and hotbar. Armor and external containers require their own rules.
pub fn drag(slots:&mut Slots,cat:&Catalog,a:u8,b:u8)->Result<(),Error>{
 if a>=34||b>=34{return Err(Error::Invalid);}if a==b{return Ok(());}let Some(mut first)=slots.get(&a).cloned() else{return Ok(());};
 /*HAZSWAP*/if a<30&&(30..34u8).contains(&b){let on=first.name=="hazmat"&&b==31;let off=first.name!="hazmat"&&slots.get(&31).is_some_and(|i|i.name=="hazmat");if on||off{let mut next=slots.clone();next.remove(&a);let worn:Vec<_>=(30..34u8).filter_map(|i|next.remove(&i)).collect();for it in worn{let free=std::iter::once(a).chain(0..30u8).find(|i|!next.contains_key(i)).ok_or(Error::Full)?;next.insert(free,it);}next.insert(b,first);if !valid_armor(&next,cat){return Err(Error::Invalid);}*slots=next;return Ok(());}}
 if a>=30||b>=30{let mut next=slots.clone();next.remove(&a);if let Some(other)=next.insert(b,first){next.insert(a,other);}if !valid_armor(&next,cat){return Err(Error::Invalid);}*slots=next;return Ok(());}
 if let Some(mut second)=slots.get(&b).cloned(){if first.name==second.name&&first.skin==second.skin&&first.ammo==second.ammo&&first.durability==second.durability{
  let cap=cat.items.get(&first.name).ok_or(Error::Unknown)?.stack;let n=first.amount.min(cap.saturating_sub(second.amount));if n==0{return Ok(());}first.amount-=n;second.amount+=n;
  if first.amount==0{slots.remove(&a);}else{slots.insert(a,first);}slots.insert(b,second);return Ok(());}}
 slots.remove(&a);if let Some(second)=slots.insert(b,first){slots.insert(a,second);}Ok(())
}
pub fn split(slots:&mut Slots,a:u8,n:u32)->Result<(),Error>{if a>=30||n==0{return Err(Error::Invalid);}let mut item=slots.get(&a).cloned().ok_or(Error::Unknown)?;if n>=item.amount{return Err(Error::Invalid);}let free=(0..24).find(|i|!slots.contains_key(i)).ok_or(Error::Full)?;slots.get_mut(&a).unwrap().amount-=n;item.amount=n;slots.insert(free,item);Ok(())}

/// SOLO armor uses slots 30..33; a hazmat occupies the torso alone.
pub fn valid_armor(slots:&Slots,cat:&Catalog)->bool{if slots.get(&31).is_some_and(|i|i.name=="hazmat"){return (30..34).filter(|i|slots.contains_key(i)).count()==1&&slots[&31].amount==1;}for (i,kind) in [(30,"Head Equipment"),(31,"Torso Equipment"),(32,"Legs Equipment"),(33,"Feet Equipment")]{if let Some(it)=slots.get(&i){if it.amount!=1||cat.items.get(&it.name).is_none_or(|d|d.category!=kind){return false;}}}true}
#[cfg(test)]mod armor_tests{use super::*;#[test]fn equip_rules(){let c=Catalog::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../01_SURVIVAL_1X_7778/gameplay_manifest.json")).unwrap();let mut s=Slots::new();s.insert(0,c.item("metal.helmet",1,-1).unwrap());s.insert(1,c.item("hazmat",1,-1).unwrap());assert!(drag(&mut s,&c,0,31).is_err());drag(&mut s,&c,0,30).unwrap();let old=s.clone();assert!(drag(&mut s,&c,1,31).is_err());assert_eq!(s,old);drag(&mut s,&c,30,0).unwrap();drag(&mut s,&c,1,31).unwrap();assert!(drag(&mut s,&c,0,30).is_err());}}

/// Original SOLO /item amount and skin syntax, with the existing test-branch cap.
pub fn dev_amount_skin(tokens:&[&str])->std::io::Result<(u32,i32)>{let mut nums=Vec::new();let mut skin=-1;for t in tokens{if let Some(v)=t.strip_prefix('s').or_else(||t.strip_prefix('S')){skin=v.parse::<i32>().ok().filter(|v|*v>=0).ok_or_else(||std::io::Error::other("invalid skin"))?;}else{nums.push(t.parse::<u32>().map_err(|_|std::io::Error::other("invalid amount or skin"))?);}}let amount=nums.first().copied().unwrap_or(1);if !(1..=10000).contains(&amount)||nums.len()>2{return Err(std::io::Error::other("amount 1..10000"));}if let Some(&v)=nums.get(1){skin=i32::try_from(v).map_err(std::io::Error::other)?;}Ok((amount,skin))}
#[cfg(test)]mod dev_tests{use super::*;#[test]fn original_item_arguments(){assert_eq!(dev_amount_skin(&[]).unwrap(),(1,-1));assert_eq!(dev_amount_skin(&["10","s123"]).unwrap(),(10,123));assert_eq!(dev_amount_skin(&["10","123"]).unwrap(),(10,123));assert!(dev_amount_skin(&["0"]).is_err());}}
/// Original four armor parts, two held game items, 20 medkits and 400 inventory units.
/// Work on a copy so missing catalog entries cannot leave a partial update.
pub fn dev_kit_pvp(slots:&mut Slots,catalog:&Catalog)->std::io::Result<u32>{let mut next=slots.clone();for (slot,name,ammo) in [(30,"metal.helmet",-1),(31,"metal.chestplate",-1),(32,"metal.leggings",-1),(33,"metal.boots",-1),(24,"assault.rifle",30),(25,"hunting.rifle",2)]{let mut i=catalog.item(name,1,-1).ok_or_else(||std::io::Error::other("kit catalog item"))?;i.ammo=ammo;next.insert(slot,i);}let med=catalog.items.get("medkit").ok_or_else(||std::io::Error::other("kit medkit"))?.stack.min(20);next.insert(26,catalog.item("medkit",med,-1).unwrap());let mut left=0;for (name,n) in [("medkit",20-med),("556.bullet",400)]{if n>0{let i=catalog.item(name,n,-1).ok_or_else(||std::io::Error::other("kit item"))?;left+=give(&mut next,catalog,&i,false).map_err(|_|std::io::Error::other("kit inventory"))?.0;}}*slots=next;Ok(left)}

#[cfg(test)] mod item_page_tests {use super::*;#[test]fn all_original_items_resolve(){let c=Catalog::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../01_SURVIVAL_1X_7778/gameplay_manifest.json")).unwrap();assert_eq!(c.items.len(),102);for (n,d) in &c.items{assert_eq!(c.resolve_item(&d.id.to_string()),Some(n.as_str()));assert_eq!(c.resolve_item(&n.to_uppercase()),Some(n.as_str()));}assert!(c.item_page("",9).contains("9/9"));assert!(c.item_page("nonexistent",1).contains("Предметы: 0"));}}
