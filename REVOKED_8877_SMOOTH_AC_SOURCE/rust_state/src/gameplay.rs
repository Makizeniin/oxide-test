//! Connected offline gameplay state. Not a public server: no physics engine, RPC output,
//! ban/device policy, world persistence, networking or full anti-cheat integrated here.
use crate::{inventory::{self,Catalog},session::{Action,Command,Move},world::{Entity,World},store::Record};
use revoked_core::{crafting::{self,Queue,Slots},terrain::Terrain};
use serde::Deserialize;
use serde_json::{json,Value};
use std::{collections::{BTreeMap,BTreeSet},io,path::Path,sync::Arc};
fn err(s:&str)->io::Error{io::Error::new(io::ErrorKind::InvalidData,s)}
fn distance(a:[f64;3],b:[f64;3])->f64{a.iter().zip(b).map(|(x,y)|(x-y).powi(2)).sum::<f64>().sqrt()}

#[derive(Deserialize)]struct Ore{kind:String,prefab:String,position:[f64;3],yaw:f64,scale:f64,biome:String,health:f64}
#[derive(Deserialize)]struct Tool{damage:f64,efficiency:f64,cooldown:f64}
#[derive(Deserialize)]struct Tools{tools:BTreeMap<String,Tool>,research:BTreeMap<String,ResearchNode>}
#[derive(Deserialize)]struct ResearchNode{cost:u32,parents:Vec<String>}
#[derive(Deserialize)]struct Balance{tree_base_yield_per_damage:f64,tree_finish_bonus:u32,tool_wear_per_hit:f32}
fn read<T:serde::de::DeserializeOwned>(p:&Path)->io::Result<T>{serde_json::from_reader(std::io::BufReader::new(std::fs::File::open(p)?)).map_err(io::Error::other)}
pub const DEFAULT_LEVEL:i32=100;
pub struct Game {pub geometry:crate::native_collision::NativeGeometry,pub world:World,pub catalog:Catalog,pub terrain:Terrain,pub scene:crate::static_scene::StaticScene,pub rate:f64,pub shop:crate::virtual_shop::Shop,pub special:crate::special::Special,pub buildings:crate::building::Buildings,pub spawns:crate::spawns::Spawns,tools:Tools,balance:Balance,corpses:BTreeMap<u32,Corpse>,animal_respawns:Vec<(f64,Entity)>,animal_patrol:BTreeMap<u32,([f64;3],[f64;3],f64,f64,f64)>}
static HARVEST_NOTE:std::sync::Mutex<Vec<(u32,String,u32)>>=std::sync::Mutex::new(Vec::new());impl Game{pub fn take_harvest(&self,id:u32)->Vec<(String,u32)>{let mut r=Vec::new();if let Ok(mut v)=HARVEST_NOTE.lock(){let mut k=Vec::new();for x in v.drain(..){if x.0==id{r.push((x.1,x.2));}else{k.push(x);}}*v=k;}r}}
#[derive(Clone)]struct Corpse{items:Vec<crafting::Item>,hits:u32,expires:f64}
struct AirState{since:f64,start_y:f64,anchor_y:f64,hover_since:f64,fast_rise:f64,last_y:f64}
impl AirState{
 fn new(now:f64,previous_y:f64,start_y:f64)->Self{Self{since:now,start_y,anchor_y:previous_y,hover_since:now,fast_rise:0.,last_y:previous_y}}
 fn observe(&mut self,y:f64,now:f64,dt:f64)->Option<&'static str>{
  let dy=y-self.last_y;self.last_y=y;
  if dy>0.&&dy/dt.max(0.001)>5.5{self.fast_rise+=dy;}else if dy< -0.08{self.fast_rise=0.;}
  let elapsed=now-self.since;
  if elapsed>=0.25&&self.fast_rise>3.5&&y-self.start_y>3.5{return Some("jump height");}
  if elapsed>=0.50&&y-self.start_y>3.8&&dy>= -0.15{return Some("unsupported ascent");}
  if (y-self.anchor_y).abs()>1.15{self.anchor_y=y;self.hover_since=now;}
  if elapsed>=4.5&&now-self.hover_since>=3.5{return Some("unsupported hover");}None
 }
}
pub struct Player {native_entries:crate::native_collision::Entries,pub id:u32,pub position:[f64;3],pub slots:Slots,pub queue:Queue,pub learned:BTreeSet<String>,pub selected:i8,ready:bool,last_move:f64,move_window:[f64;2],move_strikes:Vec<f64>,move_grace:f64,strict_budget:crate::strict_ac::MotionBudget,air:Option<AirState>,last_supported:Option<(f64,[f64;3])>,last_hit:Option<f64>,yaw:f64,pub look:f32,pub health:f32,pub hunger:f32,pub thirst:f32,pub open_box:Option<u32>,pub coins:u32,fall_start:Option<f64>,fall_pending:f32,fall_until:f64,last_consume:f64,medkit_until:f64,bandage_until:f64}
#[derive(Debug,PartialEq)]pub enum Outcome{Ready,Moved,Equipped,Harvest{amount:u32,item:String,depleted:bool},CraftQueued,CraftCancelled,InventoryChanged,Blueprints,Researched,Dropped{entity:u32,item:String,amount:u32},PickedUp{item:String,amount:u32},Looked,Consumed(String),Barrel{entity:u32,depleted:bool},Animal{entity:u32,died:bool}}
impl Game{
 pub fn open(root:&Path)->Result<Self,Box<dyn std::error::Error>>{
 let dir=root.join("01_SURVIVAL_1X_7778");let mut world=World::from_resources(&dir.join("resource_world.json"))?;
 let ores:Vec<Ore>=read(&dir.join("ore_layout_solo.json"))?;for r in ores {if r.kind!="ore"{return Err(err("ore layout").into());}let mut e=Entity::new(Arc::from(r.kind),Arc::from(r.prefab),r.position,r.health);e.yaw=r.yaw;e.scale=r.scale;e.biome=Arc::from(r.biome);world.insert(e)?;}
 let spawns=crate::spawns::Spawns::open(&dir.join("spawns.json"),&root.join("spawns_override.json"))?;
 let tools:Tools=read(&dir.join("gameplay_manifest.json"))?;let balance:Balance=read(&dir.join("gameplay_config.json"))?;
 if !balance.tree_base_yield_per_damage.is_finite()||balance.tree_base_yield_per_damage<0.||!balance.tool_wear_per_hit.is_finite()||balance.tool_wear_per_hit<0.||tools.tools.values().any(|t|!t.damage.is_finite()||t.damage<0.||!t.efficiency.is_finite()||t.efficiency<0.||!t.cooldown.is_finite()||t.cooldown<=0.){return Err(err("invalid harvest configuration").into());}
 let terrain=Terrain::open(&root.join("00_SHARED_STATIC/terrain-4128ad82-8396802.bin"),2049)?;let mut scene=crate::static_scene::StaticScene::open(&dir.join("static_scene_world_obb.json"),&terrain)?;scene.load_manual(&root.join("manual_colliders.json"))?;
 let catalog=Catalog::load(&dir.join("gameplay_manifest.json"))?;/*PUMPKINS*/{let mut tp:Vec<(u32,[f64;3])>=world.iter().filter(|e|e.kind.as_ref()=="tree"&&e.biome.as_ref()=="temperate").map(|e|(e.id,e.position)).collect();tp.sort_by_key(|t|t.0);let mut n=0u32;for (i,(_,p)) in tp.iter().enumerate(){if i%12!=0{continue;}let a=(i as f64)*2.399;let r=3.0+(i%4) as f64;let x=p[0]+a.sin()*r;let z=p[2]+a.cos()*r;let y=terrain.height(x,z).unwrap_or(p[1])+0.2;if let Some(item)=catalog.item("pumpkin",1,-1){let mut e=Entity::new(Arc::from("pickup"),Arc::from("Resources/objects/plants/pumpkin.prefab"),[x,y,z],1.);/*PUMPKINS2*/e.item=Some(item);if let Ok(id)=world.insert(e){let _=world.expire_at(id,u64::MAX/4);n+=1;}}}eprintln!("PUMPKINS spawned={}",n);}let rate=crate::settings::load_rate(&dir.join("server_rates.json"))?;let shop=crate::virtual_shop::Shop::open(&dir.join("virtual_shop.json"),&catalog)?;let special=crate::special::Special::open(&dir.join("special_layout_solo.json"),&mut world,&catalog,rate)?;let geometry=crate::native_collision::NativeGeometry::open(&dir.join("collider_geometry_apk.json"))?;Ok(Self{geometry,world,catalog,terrain,scene,rate,shop,special,buildings:Default::default(),spawns,tools,balance,corpses:BTreeMap::new(),animal_respawns:Vec::new(),animal_patrol:BTreeMap::new()})}
 pub fn spawn_index(&self,id:u32)->usize{(id.saturating_sub(1) as usize)%self.spawns.len()}
 /// Local player state only. This must not be used to admit network clients without auth.
 pub fn spawn_local(&self,id:u32,index:usize,now:f64)->io::Result<Player>{
 if id==0||id>=10000||!now.is_finite()||now<0.{return Err(err("invalid spawn"));}let p=self.spawns.get(index).ok_or_else(||err("spawn index"))?.pos;let y=self.terrain.height(p[0],p[2]).ok_or_else(||err("terrain"))?;
 let mut slots=Slots::new();slots.insert(24,self.catalog.item("stone.hatchet",1,-1).ok_or_else(||err("missing starter"))?);slots.insert(25,self.catalog.item("torch",1,-1).ok_or_else(||err("missing starter"))?);
 Ok(Player{native_entries:Default::default(),id,position:[p[0],y+0.3,p[2]],slots,queue:Queue::default(),learned:BTreeSet::new(),selected:0,ready:false,last_move:now,move_window:[0.;2],move_strikes:Vec::new(),move_grace:now+1.,strict_budget:crate::strict_ac::MotionBudget::new(now),air:None,last_supported:None,last_hit:None,yaw:0.,look:0.,health:100.,hunger:100.,thirst:100.,open_box:None,coins:0,fall_start:None,fall_pending:0.,fall_until:0.,last_consume:-10.,medkit_until:0.,bandage_until:0.})}
 /// Restore only explicit gameplay fields, without changing roles/coins/unknown fields.
 pub fn restore_local(&self,id:u32,index:usize,now:f64,record:&Record)->Result<Player,Box<dyn std::error::Error>>{
 let mut p=self.spawn_local(id,index,now)?;if let Some(v)=record.get("position"){let pos:[f64;3]=serde_json::from_value(v.clone())?;if pos.iter().any(|x|!x.is_finite())||pos[0].abs()>1536.||pos[2].abs()>1536.{return Err(err("saved position").into());}let ground=self.terrain.height(pos[0],pos[2]).ok_or_else(||err("saved terrain"))?;p.position=if pos[1]<ground-1.25{[pos[0],ground+0.15,pos[2]]}else{pos};}
 #[derive(Deserialize)]struct Saved{name:String,amount:u32,durability:f32,ammo:i32,#[serde(default="skin_default")]skin:i32}
 fn skin_default()->i32{-1}
 if let Some(v)=record.get("slots"){let s:BTreeMap<u8,Saved>=serde_json::from_value(v.clone())?;let mut slots=Slots::new();for(i,r)in s{let d=self.catalog.items.get(&r.name).ok_or_else(||err("unknown saved item"))?;if i>33||r.amount==0||r.amount>d.stack||!r.durability.is_finite(){return Err(err("saved slot").into());}slots.insert(i,crafting::Item{name:r.name,amount:r.amount,durability:r.durability,ammo:r.ammo,skin:r.skin});}p.slots=slots;}
 if let Some(v)=record.get("selected"){p.selected=serde_json::from_value(v.clone())?;if !(-1..6).contains(&p.selected){return Err(err("saved selected").into());}}
 if let Some(v)=record.get("blueprints"){p.learned=serde_json::from_value(v.clone())?;}
 for (key,stat) in [("health",&mut p.health),("hunger",&mut p.hunger),("thirst",&mut p.thirst)]{if let Some(v)=record.get(key){let n=v.as_f64().ok_or_else(||err("saved stat"))?;if !(0.0..=100.0).contains(&n){return Err(err("saved stat").into());}*stat=n as f32;}}
 if let Some(v)=record.get("coins"){p.coins=v.as_u64().and_then(|x|u32::try_from(x).ok()).filter(|&x|x<=1_000_000).ok_or_else(||err("saved coins"))?;}
 if let Some(v)=record.get("queue"){p.queue=inventory::restore_queue(v,&self.catalog,now)?;}
 Ok(p)}
 pub fn prepare_login(&self,p:&mut Player,index:usize,now:f64)->io::Result<()> {
  if p.health<=0.{let starter=self.spawn_local(p.id,index,now)?;p.position=starter.position;p.health=100.;p.hunger=100.;p.thirst=100.;if p.slots.is_empty(){p.slots=starter.slots;p.selected=starter.selected;}}
  let mut pos=p.position;let ground=self.terrain.height(pos[0],pos[2]).ok_or_else(||err("login terrain"))?;if pos[1]<ground+0.15{pos[1]=ground+0.3;}
  for _ in 0..4{let probe=[pos[0],pos[1]+0.8,pos[2]];let floor=self.buildings.floor_below(&self.world,probe).into_iter().chain(self.scene.floor_below(probe)).max_by(f64::total_cmp);if let Some(h)=floor{if h>pos[1]-0.15{pos[1]=h+0.3;continue;}}break;}
  self.teleport(p,pos,now)?;p.move_grace=now+3.;Ok(())
 }
 pub fn dispatch(&mut self,p:&mut Player,cmd:Command,now:f64)->io::Result<Outcome>{
 if cmd.owner!=p.id||!now.is_finite()||now<0.{return Err(err("command owner/time"));}if cmd.action==Action::Ready{p.ready=true;return Ok(Outcome::Ready);}if !p.ready||p.health<=0.{return Err(err("player not ready"));}
 match cmd.action{Action::Consume(n)=>self.consume_item(p,n,now),Action::Chat(_)|Action::Console(_)|Action::Aim(_)|Action::StopLoot|Action::InteractComponent(..)|Action::SwitchRecycler(..)|Action::SwitchFire(..)|Action::RepairStation(_)|Action::Keylock(_)|Action::EnterLockCode(_)|Action::ExternalDrag(..)|Action::ExternalDrop(..)|Action::TeamCreate(_)|Action::TeamInvite(_)|Action::TeamAnswer(_)|Action::TeamKick(_)|Action::TeamLeave|Action::ClientInfo(..)|Action::ClearCupboard(_)|Action::ShopAdd(..)|Action::ShopRemove(..)|Action::ShopBuy(..)|Action::Landed(_)|Action::ResetCharacter|Action::Respawn(_)|Action::StoreBuy(..)|Action::Reload(..)|Action::FireAnim|Action::ExitSeat|Action::GameToolHit(..)|Action::GameShot(..)|Action::SpearLaunch(..)|Action::Build(..)|Action::BuildShort(..)|Action::IgnoredClientFx=>Err(err("handled by network runtime")),Action::Ready=>unreachable!(),Action::Move(m)=>{self.movement(p,m,now)?;Ok(Outcome::Moved)},Action::Equip(n)=>{if !(-1..6).contains(&n){return Err(err("slot"));}p.selected=n;Ok(Outcome::Equipped)},Action::Drag(a,b)=>{inventory::drag(&mut p.slots,&self.catalog,a,b).map_err(|_|err("inventory drag"))?;Ok(Outcome::InventoryChanged)},Action::Split(a,n)=>{inventory::split(&mut p.slots,a,n).map_err(|_|err("inventory split"))?;Ok(Outcome::InventoryChanged)},Action::Look(a)=>{if !a.is_finite()||a.abs()>360.{return Err(err("look angle"));}p.look=(a*10.).round_ties_even()/10.;Ok(Outcome::Looked)},Action::Drop(slot)=>self.drop_slot(p,slot,now),Action::Pickup(id)=>self.pickup(p,id,now),Action::Harvest(id)=>self.harvest(p,id,now),Action::Blueprints=>Ok(Outcome::Blueprints),Action::Research(name)=>{let n=self.tools.research.get(&name).ok_or_else(||err("unknown blueprint"))?;if p.learned.contains(&name)||!n.parents.is_empty()&&!n.parents.iter().any(|parent|p.learned.contains(parent)){return Err(err("blueprint prerequisite"));}crafting::consume(&mut p.slots,&BTreeMap::from([("scrap".to_string(),n.cost)])).map_err(|_|err("research cost"))?;p.learned.insert(name);Ok(Outcome::Researched)},Action::Craft(name,amount,skin)=>{let r=self.catalog.recipe(&name).ok_or_else(||err("recipe"))?;p.queue.enqueue(&mut p.slots,&p.learned,&name,&r,amount,skin,self.rate,now).map_err(|_|err("craft rejected"))?;Ok(Outcome::CraftQueued)},Action::Cancel(i)=>{let mut copy=p.slots.clone();let cat=&self.catalog;p.queue.cancel(i,now,|costs|{for(n,a)in costs{let it=cat.item(n,*a,-1).ok_or(crafting::Error::Unknown)?;inventory::give(&mut copy,cat,&it,true).map_err(|_|crafting::Error::Delivery)?;}Ok(())}).map_err(|_|err("cancel rejected"))?;p.slots=copy;Ok(Outcome::CraftCancelled)}}}
 /// Separate packet arrival time from world processing latency. Do not treat a stalled
 /// world queue as fresh speed/flight evidence; physical checks always remain active.
 pub fn motion_time(&self,p:&mut Player,arrival:f64,now:f64)->f64{
  if now-arrival>0.15{p.move_window=[0.;2];p.move_strikes.clear();p.air=None;p.last_supported=None;p.move_grace=now+1.5;}
  arrival.min(now).max(p.last_move)
 }
 /// Preliminary movement validation only: no building/mesh/vehicle support.
 fn movement(&self,p:&mut Player,m:Move,now:f64)->io::Result<()>{
 if now<p.last_move||m.state>7||m.position.iter().chain(m.direction.iter()).chain(m.velocity.iter()).any(|x|!x.is_finite()||x.abs()>=1e6)||!m.yaw.is_finite()||m.position[0].abs()>1536.||m.position[2].abs()>1536.{return Err(err("invalid movement"));}
 let ground=self.terrain.height(m.position[0],m.position[2]).ok_or_else(||err("terrain"))?;if m.position[1]<ground-1.25{return Err(err("below terrain"));}
 let dt=(now-p.last_move).max(0.0005);let horizontal=((m.position[0]-p.position[0]).powi(2)+(m.position[2]-p.position[2]).powi(2)).sqrt();let dy=(m.position[1]-p.position[1]).abs();
 // SOLO collision_v3 + sess_2.ac_move: packet bursts are not proof of excessive speed.
 if distance(m.position,p.position)>60. {return Err(err("movement over 60m"));}
 if dt>1.0 {p.move_grace=now+1.5;p.move_window=[0.;2];if horizontal.max(dy)>(14.*dt.min(10.)*2.25+5.).max(15.){return Err(err("movement after gap"));}}
 else if now>=p.move_grace&&(0.08..=0.5).contains(&dt)&&horizontal.max(dy)>(14.*dt*2.25).max(10.){return Err(err("untrusted teleport"));}
 // Python speed window, repeated evidence and actual elapsed packet time.
 if now<p.move_grace||dt>1.0{p.move_window=[0.;2];p.move_strikes.clear();}
 else {p.move_window[0]+=horizontal;p.move_window[1]+=dt;if p.move_window[1]>=1.0{let speed=p.move_window[0]/p.move_window[1];p.move_window=[0.;2];p.move_strikes.retain(|t|now-*t<8.);if speed>14.{p.move_strikes.push(now);if p.move_strikes.len()>=3{p.move_strikes.clear();return Err(err("sustained speed"));}}else{p.move_strikes.clear();}}}
 if self.scene.blocks_move(p.position,m.position){return Err(err("static map obstacle"));}if self.buildings.movement_blocked(&self.world,&self.geometry,&mut p.native_entries,p.position,m.position,now){return Err(err("native construction obstacle"));}
 // Client enum: AIRBORNE=4, CLIMBING=5. Verify actual support.
 let supported=m.position[1]<=ground+0.82||self.scene.supports(m.position)||self.buildings.native_support(&self.world,&self.geometry,m.position)||(ground<0.&&(-3.0..=3.0).contains(&m.position[1]));
 let static_ladder=m.state==5&&self.scene.near_ladder(p.position)&&self.scene.near_ladder(m.position)&&horizontal<=2.8*dt+0.18&&dy<=4.5*dt+0.35;
 if supported||static_ladder {p.last_supported=Some((now,m.position));p.air=None;}
 else if now<p.move_grace||dt>0.75{p.air=None;p.last_supported=None;}
 else {let y=m.position[1];let origin=p.last_supported.filter(|(t,_)|now-*t<10.).map(|(_,pos)|pos);let air=p.air.get_or_insert_with(||AirState::new(now,p.position[1],origin.map_or(p.position[1],|q|q[1])));
  if let Some(reason)=air.observe(y,now,dt){
   if let Some(q)=origin.filter(|q|distance(*q,p.position)<30.){let grounded=self.terrain.height(q[0],q[2]).is_some_and(|h|q[1]>=h-0.3&&q[1]<=h+0.85)||self.scene.supports(q)||self.buildings.native_support(&self.world,&self.geometry,q);if grounded{p.position=q;p.native_entries.clear();p.fall_start=None;p.fall_pending=0.;p.fall_until=0.;}}
   p.air=None;p.last_move=now;return Err(err(reason));
  }
 }
 if now<p.move_grace||dt>1.0{p.strict_budget=crate::strict_ac::MotionBudget::new(now);}else if !p.strict_budget.admit(now,horizontal){return Err(err("strict speed budget"));}
 if m.position[1]<p.position[1]-0.05{p.fall_start=Some(p.fall_start.unwrap_or(p.position[1]).max(p.position[1]));}else if m.position[1]>p.position[1]+0.05{p.fall_start=None;}
 if supported{if let Some(start)=p.fall_start.take(){let descent=(start-m.position[1]).max(0.);p.fall_pending=(((2.*9.81*descent).sqrt()-16.)*4.).clamp(0.,100.) as f32;p.fall_until=now+1.0;}}
 p.last_move=now;p.position=m.position;p.yaw=m.yaw.rem_euclid(360.);Ok(())}
 /// Temporary ground items, matching the SOLO 600-second lifetime. No drop persistence in this test runtime.
 fn drop_slot(&mut self,p:&mut Player,slot:u8,now:f64)->io::Result<Outcome>{
  if slot>=34{return Err(err("drop slot"));}
  let item=p.slots.get(&slot).cloned().ok_or_else(||err("empty slot"))?;
  let outcome=self.drop_item_at(p,&item,now)?;p.slots.remove(&slot);Ok(outcome)
 }
 pub fn drop_box_slot(&mut self,p:&Player,id:u32,slot:u8,now:f64)->io::Result<Outcome>{
  if p.open_box!=Some(id)||!self.special.accessible(&self.world,id,p.position){return Err(err("container unavailable"));}
  let b=self.special.boxes.get(&id).ok_or_else(||err("container unavailable"))?;if slot>=b.capacity{return Err(err("slot"));}
  let item=b.slots.get(&slot).cloned().ok_or_else(||err("empty slot"))?;let outcome=self.drop_item_at(p,&item,now)?;self.special.boxes.get_mut(&id).ok_or_else(||err("container unavailable"))?.slots.remove(&slot);Ok(outcome)
 }
 fn drop_item_at(&mut self,p:&Player,item:&crafting::Item,now:f64)->io::Result<Outcome>{
  if self.world.iter().filter(|e|e.kind.as_ref()=="pickup").count()>=512{return Err(err("temporary drop limit"));}
  let a=p.yaw.to_radians();let [x,y,z]=p.position;let x=x+a.sin()*1.3;let z=z+a.cos()*1.3;
  let floor=self.terrain.height(x,z).ok_or_else(||err("drop terrain"))?;
  let pos=[x,(y+0.2).max(floor+0.15),z];
  let model=pickup_model(&item.name);
  let mut e=Entity::new(Arc::from("pickup"),Arc::from(format!("Resources/pickups/{model}_Pickup.prefab")),pos,1.);
  e.item=Some(item.clone());let id=self.world.insert(e)?;
  if let Err(e)=self.world.expire_at(id,((now+600.)*1000.) as u64){self.world.remove(id);return Err(e);}
  Ok(Outcome::Dropped{entity:id,item:item.name.clone(),amount:item.amount})
 }
 fn pickup(&mut self,p:&mut Player,id:u32,now:f64)->io::Result<Outcome>{
  let e=self.world.get(id).ok_or_else(||err("unknown pickup"))?;
  if e.kind.as_ref()!="pickup"||distance(p.position,e.position)>6.||e.expiry_ms().is_none_or(|ms|ms<=(now*1000.) as u64){return Err(err("pickup unavailable"));}
  let item=e.item.clone().ok_or_else(||err("pickup missing item"))?;
  let mut slots=p.slots.clone();let (left,_)=inventory::give(&mut slots,&self.catalog,&item,false).map_err(|_|err("pickup inventory"))?;
  let received=item.amount-left;if received==0{return Err(err("inventory full"));}
  // Partial pickup uses a NEW netId. The existing replica planner sends Destroy for the old ID before spawning the remainder.
  if left>0{let mut remainder=e.clone();let due=e.expiry_ms().unwrap();remainder.item.as_mut().unwrap().amount=left;let new_id=self.world.insert(remainder)?;
   if let Err(e)=self.world.expire_at(new_id,due){self.world.remove(new_id);return Err(e);}}
  self.world.remove(id);p.slots=slots;Ok(Outcome::PickedUp{item:item.name,amount:received})
 }
 /// Python SOLO uses stationary wildlife until a verified movement serializer exists.
 /// Resolve the client's in-game launch using the existing world collision queries.
 pub fn launch_spear(&mut self,p:&mut Player,_claimed:i64,origin:[f64;3],angles:[f64;3],targets:&[(u32,[f64;3])],now:f64)->io::Result<(Option<u32>,bool)> {
  if !p.ready||p.health<=0.||!(0..6).contains(&p.selected)||distance(origin,p.position)>3.5||origin.iter().chain(angles.iter()).any(|v|!v.is_finite())||p.last_hit.is_some_and(|t|now<t+0.9){return Err(err("launch rejected"));}
  let slot=24+p.selected as u8;let mut item=p.slots.get(&slot).cloned().ok_or_else(||err("empty slot"))?;
  if !matches!(item.name.as_str(),"wooden.spear"|"iron.spear")||item.durability==0.{return Err(err("invalid spear"));}
  if self.scene.blocks_ray([p.position[0],p.position[1]+1.,p.position[2]],origin)||self.buildings.blocked(&self.world,p.position,origin){return Err(err("blocked launch"));}
  let pitch=angles[0].to_radians();let yaw=angles[1].to_radians();let direction=[yaw.sin()*pitch.cos(),-pitch.sin(),yaw.cos()*pitch.cos()];
  let animals:Vec<_>=self.world.visible(p.position)?.into_iter().filter_map(|id|self.world.get(id).filter(|e|e.kind.as_ref()=="animal"&&!e.animal_dead).map(|e|(id,e.position))).collect();
  let mut impact=origin;let mut hit=None;let mut animal=false;
  for step in 1..=120{let t=step as f64*0.05;let next=[origin[0]+direction[0]*35.*t,origin[1]+direction[1]*35.*t-4.905*t*t,origin[2]+direction[2]*35.*t];
   let Some(ground)=self.terrain.height(next[0],next[2])else{break;};
   if self.scene.blocks_ray(impact,next)||self.buildings.blocked(&self.world,impact,next){break;}
   if next[1]<=ground{impact=[next[0],ground,next[2]];break;}
   // Use a sampled game segment rather than the client's claimed target.
   let mid=std::array::from_fn(|i|(impact[i]+next[i])/2.);impact=next;
   if let Some((id,_))=targets.iter().find(|(_,pos)|distance(mid,[pos[0],pos[1]+1.,pos[2]])<1.0){hit=Some(*id);break;}
   if let Some((id,_))=animals.iter().find(|(_,pos)|distance(mid,[pos[0],pos[1]+0.55,pos[2]])<1.25){hit=Some(*id);animal=true;break;}
  }
  if let Some(floor)=self.terrain.height(impact[0],impact[2]){let y=self.scene.floor_below(impact).into_iter().chain(self.buildings.floor_below(&self.world,impact)).fold(floor,f64::max);impact[1]=y+0.3;}
  if item.durability<0.{item.durability=self.catalog.items[&item.name].durability;}item.durability=(item.durability-8.).max(0.);item.amount=1;
  if item.durability>0.{if self.world.iter().filter(|e|e.kind.as_ref()=="pickup").count()>=512{return Err(err("temporary drop limit"));}let mut e=Entity::new(Arc::from("pickup"),Arc::from(format!("Resources/pickups/{}_Pickup.prefab",pickup_model(&item.name))),impact,1.);e.yaw=angles[1].rem_euclid(360.);e.item=Some(item);let id=self.world.insert(e)?;if let Err(e)=self.world.expire_at(id,((now+600.)*1000.)as u64){self.world.remove(id);return Err(e);}}
  p.slots.remove(&slot);p.last_hit=Some(now);Ok((hit,animal))
 }
 /// Game-only rocket launch from the existing Unity command. Resolve against map entities and colliders.
 pub fn launch_world_rocket(&mut self,p:&mut Player,origin:[f64;3],angles:[f64;3],now:f64)->io::Result<([f64;3],Option<u32>,f64)>{self.launch_world_rocket_with_players(p,origin,angles,now,&[])}
 pub fn launch_world_rocket_with_players(&mut self,p:&mut Player,origin:[f64;3],angles:[f64;3],now:f64,players:&[(u32,[f64;3])])->io::Result<([f64;3],Option<u32>,f64)>{
  if !p.ready||p.health<=0.||!(0..6).contains(&p.selected)||distance(origin,p.position)>3.5||origin.iter().chain(angles.iter()).any(|v|!v.is_finite())||p.last_hit.is_some_and(|t|now<t+1.){return Err(err("rocket launch rejected"));}
  let slot=24+p.selected as u8;let item=p.slots.get(&slot).filter(|i|i.name=="rocket.launcher"&&i.ammo>0&&i.durability!=0.).ok_or_else(||err("launcher unavailable"))?;
  let _=item;if self.scene.blocks_ray([p.position[0],p.position[1]+1.,p.position[2]],origin)||self.buildings.blocked(&self.world,p.position,origin){return Err(err("blocked launch"));}
  let pitch=angles[0].to_radians();let yaw=angles[1].to_radians();let dir=[yaw.sin()*pitch.cos(),-pitch.sin(),yaw.cos()*pitch.cos()];
  let mut candidates:Vec<_>=self.world.iter().filter(|e|e.health>0.&&!e.animal_dead&&(matches!(e.kind.as_ref(),"animal"|"barrel"|"tree"|"ore")||self.special.owned_deployable(e.id))).filter_map(|e|{let dy=if e.kind.as_ref()=="piece"{1.05}else{0.65};let center=[e.position[0],e.position[1]+dy,e.position[2]];let t=(0..3).map(|k|(center[k]-origin[k])*dir[k]).sum::<f64>();let near=std::array::from_fn(|k|origin[k]+dir[k]*t);let r=match e.kind.as_ref(){"piece"=>1.4,"animal"=>1.0,_=>0.8};(t>=0.&&t<=600.&&distance(center,near)<=r).then_some((t,e.id))}).collect();
  for &(id,position) in players{let center=[position[0],position[1]+1.,position[2]];let t=(0..3).map(|k|(center[k]-origin[k])*dir[k]).sum::<f64>();let near=std::array::from_fn(|k|origin[k]+dir[k]*t);if t>=0.&&t<=600.&&distance(center,near)<=0.8{candidates.push((t,id));}}
  let direct=candidates.into_iter().min_by(|a,b|a.0.total_cmp(&b.0));let mut pos=origin;let mut hit=None;let mut travelled=0.;
  for step in 1..=1200{let t=step as f64*0.5;let next=std::array::from_fn(|k|origin[k]+dir[k]*t);let Some(h)=self.terrain.height(next[0],next[2])else{break;};let from=std::array::from_fn(|k|pos[k]-dir[k]*0.0002);let end=std::array::from_fn(|k|next[k]+dir[k]*0.0002);let piece=self.buildings.surface_target(&self.world,&self.geometry,from,end).map(|(f,id)|((travelled+(t-travelled+0.0004)*f-0.0002).max(travelled),id));let selected=piece.into_iter().chain(direct.filter(|(at,_)|*at<=t)).min_by(|a,b|a.0.total_cmp(&b.0));let stop=selected.map(|(at,_)|std::array::from_fn(|k|origin[k]+dir[k]*at)).unwrap_or(next);if self.scene.blocks_ray(pos,stop)||stop[1]<self.terrain.height(stop[0],stop[2]).unwrap_or(h){break;}if let Some((at,id))=selected{pos=stop;travelled=at;hit=Some(id);break;}pos=next;travelled=t;}
  let i=p.slots.get_mut(&slot).unwrap();i.ammo-=1;p.last_hit=Some(now);Ok((pos,hit,(travelled/60.).max(0.05)))
 }
 /// Virtual inventory item placed using the game map and existing launch command.
 /// The temporary entity is neither a loot pickup nor a persistent building.
 pub fn place_game_charge(&mut self,p:&mut Player,origin:[f64;3],angles:[f64;3],now:f64)->io::Result<u32>{self.place_game_charge_target(p,origin,angles,now).map(|(id,_)|id)}
 pub fn place_game_charge_target(&mut self,p:&mut Player,origin:[f64;3],angles:[f64;3],now:f64)->io::Result<(u32,Option<u32>)>{
  if !p.ready||p.health<=0.||!(0..6).contains(&p.selected)||!now.is_finite()||distance(origin,p.position)>3.5||origin.iter().chain(angles.iter()).any(|v|!v.is_finite())||p.last_hit.is_some_and(|t|now<t+0.9){return Err(err("charge placement rejected"));}
  let slot=24+p.selected as u8;
  if !p.slots.get(&slot).is_some_and(|it|it.name=="explosive.charge"&&it.amount>0){return Err(err("charge item unavailable"));}
  if self.world.iter().filter(|e|e.kind.as_ref()=="game_charge").count()>=128{return Err(err("temporary charge limit"));}
  let eye=[p.position[0],p.position[1]+1.,p.position[2]];
  if self.scene.blocks_ray(eye,origin)||self.buildings.blocked(&self.world,eye,origin){return Err(err("blocked placement"));}
  // Use a bounded game-space interaction, rather than introducing a separate physics engine.
  let yaw=angles[1].to_radians();let pitch=angles[0].to_radians();let dir=[yaw.sin()*pitch.cos(),-pitch.sin(),yaw.cos()*pitch.cos()];
  let mut pos=origin;let mut target=None;
  for n in 1..=24{let t=n as f64*0.25;let next=std::array::from_fn(|k|origin[k]+dir[k]*t);let Some(y)=self.terrain.height(next[0],next[2])else{break;};let from=std::array::from_fn(|k|pos[k]-dir[k]*0.0002);let end=std::array::from_fn(|k|next[k]+dir[k]*0.0002);if let Some((t,id))=self.buildings.surface_target(&self.world,&self.geometry,from,end){let hit=std::array::from_fn(|i|from[i]+(end[i]-from[i])*t);if self.scene.blocks_ray(pos,hit)||hit[1]<self.terrain.height(hit[0],hit[2]).unwrap_or(y){break;}pos=hit;target=Some(id);break;}if self.scene.blocks_ray(pos,next){break;}if next[1]<=y{pos=[next[0],y+0.05,next[2]];break;}pos=next;}
  let floor=self.terrain.height(pos[0],pos[2]).ok_or_else(||err("charge terrain"))?;if pos[1]<floor{pos[1]=floor+0.05;}
  let mut e=Entity::new(Arc::from("game_charge"),Arc::from("Resources/pickups/Explosive Charge_Pickup.prefab"),pos,1.);e.yaw=angles[1].rem_euclid(360.);
  let id=self.world.insert(e)?;let it=p.slots.get_mut(&slot).unwrap();it.amount-=1;if it.amount==0{p.slots.remove(&slot);}p.last_hit=Some(now);Ok((id,target))
 }
 pub fn structure_splash(&self,id:u32,pos:[f64;3],direct:Option<u32>)->Option<f64>{let e=self.world.get(id)?;if e.kind.as_ref()!="piece"||e.health<=0.{return None;}if Some(id)==direct{return Some(200.);}let nearest=self.buildings.splash_surface(&self.world,&self.geometry,id,pos).unwrap_or(e.position);let d=distance(pos,nearest);let radius=3.5;if d>=radius||self.scene.blocks_ray(pos,nearest){return None;}Some(200.*(1.-0.5*d/radius))}
 pub fn barrel_damage(&mut self,id:u32,damage:f64,now:f64)->io::Result<bool>{
  if !damage.is_finite()||damage<=0.||!now.is_finite()||now<0.{return Err(err("barrel damage"));}
  let e=self.world.get(id).filter(|e|e.kind.as_ref()=="barrel"&&e.health>0.).ok_or_else(||err("barrel unavailable"))?;
  if damage<e.health{self.world.get_mut(id).unwrap().health-=damage;return Ok(false);}
  let pos=e.position;
  if self.world.iter().filter(|e|e.kind.as_ref()=="pickup").count()>=512{return Err(err("temporary drop limit"));}
  let amount=(self.special.randint(3,7) as f64*self.rate*10.).round_ties_even().max(1.) as u32;/*BARREL10X*/
  let item=self.catalog.item("scrap",amount,-1).ok_or_else(||err("scrap"))?;
  let mut drop=Entity::new(Arc::from("pickup"),Arc::from("Resources/pickups/_Bag_Pickup.prefab"),[pos[0]+0.65,pos[1]+0.2,pos[2]],1.);drop.item=Some(item);
  let new=self.world.insert(drop)?;
  if let Err(e)=self.world.expire_at(new,((now+600.)*1000.) as u64).and_then(|_|self.world.retire_until(id,((now+600.)*1000.) as u64)){self.world.remove(new);return Err(e);}
  Ok(true)
 }
 pub fn animal_damage(&mut self,id:u32,damage:f64,now:f64)->io::Result<bool>{
  let e=self.world.get(id).filter(|e|e.kind.as_ref()=="animal"&&!e.animal_dead).ok_or_else(||err("animal unavailable"))?;
  if !damage.is_finite()||damage<=0.||!now.is_finite(){return Err(err("animal damage"));}
  if damage<e.health{self.world.get_mut(id).unwrap().health-=damage;return Ok(false);}
  let mut fresh=e.clone();if let Some((home,_,_,_,_))=self.animal_patrol.remove(&id){fresh.position=home;}fresh.health=fresh.max_health;fresh.animal_dead=false;
  let ranges=if e.prefab.contains("bear_ai"){[(8,12),(6,10),(6,10),(15,15),(30,30)]}else if e.prefab.contains("deer_ai"){[(4,6),(3,5),(3,5),(10,10),(10,10)]}else if e.prefab.contains("boar_ai"){[(3,5),(3,5),(2,4),(5,5),(8,8)]}else{[(3,5),(2,4),(2,4),(1,3),(1,2)]};eprintln!("LOOT5 {} {:?}",e.prefab,ranges);
  let mut items=Vec::new();for (name,(lo,hi)) in ["raw.meat","fat.animal","bone","cloth","leather"].into_iter().zip(ranges){let n=self.special.randint(lo,hi);items.push(self.catalog.item(name,n,-1).ok_or_else(||err("animal item"))?);}
  let e=self.world.get_mut(id).unwrap();e.health=1.;e.animal_dead=true;
  /*ANIMX*/let mut items=items;for it in items.iter_mut(){it.amount=((it.amount as f64)*self.rate).round().max(1.) as _;}self.corpses.insert(id,Corpse{items,hits:5,expires:now+180.});self.animal_respawns.push((now+900.,fresh));Ok(true)
 }
 pub fn animal_tick(&mut self,now:f64){
  self.corpses.retain(|id,c|{if now>=c.expires{self.world.remove(*id);false}else{self.world.get(*id).is_some()}});
  let mut i=0;while i<self.animal_respawns.len(){if now>=self.animal_respawns[i].0{let (_,e)=self.animal_respawns.swap_remove(i);let _=self.world.insert(e);}else{i+=1;}}
 }
 /// Server-side movement; network replicas retain the same identity.
 pub fn patrol_animals(&mut self,players:&[[f64;3]],now:f64)->Vec<(u32,bool)>{self.patrol_animals_with_targets(players,&[],now)}
 pub fn patrol_animals_with_targets(&mut self,players:&[[f64;3]],targets:&[[f64;3]],now:f64)->Vec<(u32,bool)>{
  self.animal_patrol.retain(|id,_|self.world.get(*id).is_some_and(|e|!e.animal_dead));
  let ids:BTreeSet<_>=players.iter().flat_map(|p|self.world.visible(*p).unwrap_or_default()).filter(|id|self.world.get(*id).is_some_and(|e|e.kind.as_ref()=="animal"&&!e.animal_dead&&players.iter().any(|p|distance(*p,e.position)<65.))).collect();
  let mut changed=Vec::new();
  for id in ids {
   let pos=self.world.get(id).unwrap().position;
   let (home,mut goal,mut next,last,mut speed)=*self.animal_patrol.entry(id).or_insert((pos,pos,0.,now-0.05,0.));
   let dt=(now-last).clamp(0.,0.075);let old_yaw=self.world.get(id).unwrap().yaw.to_radians();
   let prefab=self.world.get(id).unwrap().prefab.clone();let bear=prefab.contains("bear");let boar=prefab.contains("boar");
   let returning=(pos[0]-home[0]).hypot(pos[2]-home[2])>55.;
   let near=targets.iter().filter(|t|(t[1]-pos[1]).abs()<4.&&distance(**t,pos)<=5.).min_by(|a,b|distance(**a,pos).total_cmp(&distance(**b,pos))).copied();
   let alert=!returning&&near.is_some();let desired=if returning{2.8}else if alert{if bear{4.8}else{4.3}}else{1.55};
   if returning{goal=home;next=0.;}else if let Some(t)=near{let dx=t[0]-pos[0];let dz=t[2]-pos[2];let len=dx.hypot(dz);if bear||boar{goal=t;if len<if bear{2.2}else{1.8}{goal=pos;}}else if len>0.01{goal=[pos[0]-dx/len*7.,pos[1],pos[2]-dz/len*7.];}next=0.;}
   else if now>=next||distance(pos,goal)<0.8{let angle=self.special.randint(0,359) as f64*std::f64::consts::PI/180.;let radius=self.special.randint(3,12) as f64;goal=[home[0]+angle.sin()*radius,home[1],home[2]+angle.cos()*radius];next=now+self.special.randint(3,7) as f64;}
   let dx=goal[0]-pos[0];let dz=goal[2]-pos[2];let len=dx.hypot(dz);let mut moved=false;
   let error=(dx.atan2(dz)-old_yaw+std::f64::consts::PI).rem_euclid(2.*std::f64::consts::PI)-std::f64::consts::PI;
   let desired=if len<0.1{0.}else{f64::min(desired,(2.*5.*len).sqrt())*(0.30+0.70*error.cos().max(0.))};speed+=(desired-speed).clamp(-8.*dt,6.*dt);
   if len>0.1&&dt>0.{
    let turn=|target:f64|{let delta=(target-old_yaw+std::f64::consts::PI).rem_euclid(2.*std::f64::consts::PI)-std::f64::consts::PI;old_yaw+delta.clamp(-240_f64.to_radians()*dt,240_f64.to_radians()*dt)};
    let heading=turn(dx.atan2(dz));
    for offset in [0_f64,35.,-35.,70.,-70.]{
     let yaw=heading+offset.to_radians();let step=(speed*dt).min(len);if step<=0.0001{break;}
     let x=pos[0]+yaw.sin()*step;let z=pos[2]+yaw.cos()*step;if x.abs()>1535.||z.abs()>1535.{continue;}
     let Some(y)=self.terrain.height(x,z)else{continue;};let Some(old_ground)=self.terrain.height(pos[0],pos[2])else{continue;};if (y-old_ground).abs()>0.65{continue;}
     let end=[x,y+(pos[1]-old_ground).clamp(-0.2,0.5),z];let a=[pos[0],pos[1]+0.65,pos[2]];let b=[end[0],end[1]+0.65,end[2]];
     if self.scene.blocks_move(pos,end)||self.buildings.blocked(&self.world,a,b){continue;}
     if self.world.relocate(id,end).is_ok(){let h=turn(yaw)/2.;let _=self.world.orient(id,[0.,h.sin(),0.,h.cos()]);moved=true;break;}
    }
   }
   if !moved{speed=0.;if len>0.1&&dt>0.{let turn=error.clamp(-240_f64.to_radians()*dt,240_f64.to_radians()*dt);let h=(old_yaw+turn)/2.;let _=self.world.orient(id,[0.,h.sin(),0.,h.cos()]);}if !alert&&!returning{next=next.min(now+0.6);}}
   self.animal_patrol.insert(id,(home,goal,next,now,speed));changed.push((id,moved));
  }changed
 }
 fn animal_harvest(&mut self,p:&mut Player,id:u32,now:f64)->io::Result<Outcome>{
  let slot=24+u8::try_from(p.selected).map_err(|_|err("tool"))?;if slot>=30{return Err(err("tool"));}
  let tool=p.slots.get(&slot).ok_or_else(||err("tool"))?;let (damage,cooldown)=self.tools.tools.get(&tool.name).map(|t|(t.damage,t.cooldown)).or_else(||match tool.name.as_str(){"wooden.spear"|"iron.spear"=>Some((30.,0.6)),"torch"=>Some((8.,0.6)),_=>None}).ok_or_else(||err("tool"))?;
  if tool.durability==0.||damage<=0.||tool.name.starts_with("building.")||(!is_harvest_tool(&tool.name)&&!tool.name.ends_with(".spear")&&(tool.name!="torch"||self.corpses.contains_key(&id)))||p.last_hit.is_some_and(|t|now<t+cooldown*0.9){return Err(err("tool or cooldown"));}
  let e=self.world.get(id).ok_or_else(||err("animal"))?;let pos=e.position;
  if distance(p.position,pos)>5.5||!self.world.visible(p.position)?.contains(&id)||(!e.animal_dead&&self.scene.blocks_ray([p.position[0],p.position[1]+0.55,p.position[2]],[pos[0],pos[1]+0.55,pos[2]]))||(!e.animal_dead&&self.buildings.blocked(&self.world,p.position,pos)){return Err(err("animal range"));}
  let mut slots=p.slots.clone();let t=slots.get_mut(&slot).unwrap();if t.durability<0.{t.durability=self.catalog.items[&t.name].durability;}if t.durability>=0.{t.durability=(t.durability-self.balance.tool_wear_per_hit).max(0.);}
  let mut died=false;
  if let Some(mut c)=self.corpses.get(&id).cloned(){
   if now>=c.expires{return Err(err("animal expired"));}let mut drops=Vec::new();
   let mut gave_one=false;for it in &mut c.items{if it.amount==0{continue;}if gave_one{break;}gave_one=true;let count=it.amount;eprintln!("HIT1 {} {}",it.name,count);HARVEST_NOTE.lock().map(|mut v|v.push((p.id,it.name.to_string(),count))).ok();/*NOTE1*/let mut part=it.clone();part.amount=count;let (left,_)=inventory::give(&mut slots,&self.catalog,&part,false).map_err(|_|err("animal loot"))?;it.amount-=count;if left>0{part.amount=left;drops.push(part);}}
   if !drops.is_empty()&&self.world.iter().filter(|e|e.kind.as_ref()=="pickup").count()+drops.len()>512{return Err(err("temporary drop limit"));}
   let mut created=Vec::new();for item in drops{let mut e=Entity::new(Arc::from("pickup"),Arc::from("Resources/pickups/_Bag_Pickup.prefab"),pos,1.);e.item=Some(item);let result=self.world.insert(e).and_then(|n|{created.push(n);self.world.expire_at(n,((now+600.)*1000.) as u64)});if let Err(e)=result{for n in created{self.world.remove(n);}return Err(e);}}
   c.hits-=1;if c.hits==0||c.items.iter().all(|i|i.amount==0){self.corpses.remove(&id);self.world.remove(id);}else{self.corpses.insert(id,c);}
  }else{died=self.animal_damage(id,damage,now)?;}
  p.slots=slots;p.last_hit=Some(now);Ok(Outcome::Animal{entity:id,died})
 }
 // Python SOLO config.py STRUCT_MELEE and sess_2.py hit_structure, game durability only.
 pub fn structure_damage_value(tool:&str,kind:&str,_grade:u8)->Option<f64>{
  let low=tool.to_ascii_lowercase();if ["hammer","building.plan","plan"].iter().any(|k|low.contains(k)){return None;}
  if low.contains("torch"){return None;}
  let pick=low.contains("pickaxe");
  let heavy=pick||low.contains("axe")&&!low.contains("hatchet");
  let spear=low.contains("spear");
  Some(match kind{
   "mining_quarry"=>0.5,"buggy"|"copter"=>0.8,
   "piece"|"cupboard"=>if pick{1./3.}else if heavy{0.25}else if spear{0.3}else if low.contains("hatchet")||low.contains("club"){0.125}else{0.19},
   _=>if heavy{15.}else if spear{18.}else if low.contains("hatchet")||low.contains("club"){7.5}else{11.}
  })
 }
 pub fn hit_structure(&mut self,p:&mut Player,id:u32,now:f64)->io::Result<bool>{
  if !p.ready||p.health<=0.||!(0..6).contains(&p.selected){return Err(err("not ready"));}
  let slot=24+p.selected as u8;let tool=p.slots.get(&slot).ok_or_else(||err("tool"))?;
  let e=self.world.get(id).ok_or_else(||err("structure missing"))?;
  if e.health<=0.||distance(e.position,p.position)>6.5||(!self.special.owned_deployable(id)&&e.kind.as_ref()!="piece"){return Err(err("structure unavailable"));}
  if !["hatchet","pickaxe","axe","knife","club","hammer","spear","torch","machete","sword","sickle","pick","salvaged."].iter().any(|k|tool.name.to_ascii_lowercase().contains(k)){return Err(err("not melee tool"));}
  let damage=Self::structure_damage_value(&tool.name,&e.kind,e.grade).ok_or_else(||err("structure tool"))?;
  let fallback=Tool{damage:0.,efficiency:0.,cooldown:0.65};let stats=self.tools.tools.get(&tool.name).unwrap_or(&fallback);if tool.durability==0.||p.last_hit.is_some_and(|t|now<t+(stats.cooldown*0.92).clamp(0.30,3.0)){return Err(err("tool cooldown"));}
  let mut a=p.position;let mut b=e.position;a[1]+=1.;b[1]+=0.8;if self.scene.blocks_ray(a,b)||self.buildings.blocked_except(&self.world,a,b,Some(id)){return Err(err("structure blocked"));}
  let dead=if e.kind.as_ref()=="piece"{self.buildings.damage_piece(&mut self.world,id,damage)?}else{self.special.damage_deployable(&mut self.world,id,damage,now)?};
  let t=p.slots.get_mut(&slot).unwrap();if t.durability<0.{t.durability=self.catalog.items[&t.name].durability;}if t.durability>=0.{t.durability=(t.durability-self.balance.tool_wear_per_hit).max(0.);}p.last_hit=Some(now);Ok(dead)
 }
 fn harvest(&mut self,p:&mut Player,id:u32,now:f64)->io::Result<Outcome>{
 if self.world.get(id).is_some_and(|e|e.kind.as_ref()=="animal"){return self.animal_harvest(p,id,now);}
 if !crafting::valid_rate(self.rate)||p.selected<0{return Err(err("rate or tool"));}let slot=24+p.selected as u8;let tool=p.slots.get(&slot).ok_or_else(||err("no tool"))?;let e=self.world.get(id).ok_or_else(||err("unknown resource"))?;let kind=e.kind.as_ref();
 let fallback=Tool{damage:10.,efficiency:0.,cooldown:0.6};let allowed=is_harvest_tool(&tool.name)||(kind=="barrel"&&matches!(tool.name.as_str(),"wooden.spear"|"iron.spear"|"torch"));let stats=self.tools.tools.get(&tool.name).unwrap_or(&fallback);
 if tool.durability==0.||stats.damage<=0.||!allowed||p.last_hit.is_some_and(|t|now<t+stats.cooldown*0.9){return Err(err("tool or cooldown"));}
 if !matches!(kind,"tree"|"ore"|"barrel")||e.health<=0.||distance(p.position,e.position)>(if kind=="ore"{5.5}else{4.25})||!self.world.visible(p.position)?.contains(&id){return Err(err("unavailable resource"));}
 let damage=e.health.min(if kind=="barrel"{melee_hp(&tool.name).unwrap_or(stats.damage)}else if kind=="ore"{match tool.name.as_str(){"pickaxe"=>5.,"stone.hatchet"=>2.,_=>stats.damage}}else{stats.damage});let depleted=damage>=e.health;
 if kind=="barrel"{let mut slots=p.slots.clone();let t=slots.get_mut(&slot).ok_or_else(||err("tool"))?;if t.durability<0.{t.durability=self.catalog.items[&t.name].durability;}if t.durability>=0.{t.durability=(t.durability-self.balance.tool_wear_per_hit).max(0.);}let depleted=self.barrel_damage(id,damage,now)?;p.slots=slots;p.last_hit=Some(now);return Ok(Outcome::Barrel{entity:id,depleted});}
 let tl=tool.name.to_ascii_lowercase();let pick=tl.contains("pick");let axe=tl.contains("axe")&&!tl.contains("hatchet")&&!pick;let (item,pool,y,bonus)=if kind=="tree"{("log",50.,if axe{5.}else{1.},0u32)}else{let (name,pl,hp0)=if e.prefab.contains("metal"){("metal.ore",30.,80.)}else if e.prefab.contains("sulph")||e.prefab.contains("sulf"){("sulfur.ore",20.,50.)}else{("stone",50.,100.)};(name,pl,if pick{pl*20./hp0}else{1.},0u32)};let mh=e.max_health.max(1.);let damage=(mh*y/pool).min(e.health);let depleted=damage>=e.health-1e-6*mh;
 let fraction=e.harvest_fraction+pool*damage/mh;let base=(fraction+1e-6).floor();let amount=((base+if depleted{f64::from(bonus)}else{0.})*self.rate*10.0).round_ties_even().max(0.) as u32;
 // HQ ore is awarded once, on depletion of a metal vein, scaled by live rate.
 let hq_amount=if depleted&&kind=="ore"&&item=="metal.ore"{self.rate.round_ties_even().max(0.) as u32}else{0};
 let pos=e.position;
 let mut slots=p.slots.clone();let mut received=amount;let mut drops=Vec::new();
 for (name,count) in [(item,amount),("hq.metal.ore",hq_amount)]{if count==0{continue;}
  let mut it=self.catalog.item(name,count,-1).ok_or_else(||err("reward"))?;
  let (left,_)=inventory::give(&mut slots,&self.catalog,&it,false).map_err(|_|err("inventory reward"))?;
  if name==item{received=count-left;}
  if left>0{it.amount=left;drops.push(it);}
 }
 let t=slots.get_mut(&slot).ok_or_else(||err("tool disappeared"))?;if t.durability<0.{t.durability=self.catalog.items[&t.name].durability;}if t.durability>=0.{t.durability=(t.durability-self.balance.tool_wear_per_hit).max(0.);}
 if !drops.is_empty()&&self.world.iter().filter(|e|e.kind.as_ref()=="pickup").count()+drops.len()>512{return Err(err("temporary drop limit"));}
 let mut created=Vec::new();for it in drops{let where_at=if it.name=="hq.metal.ore"{[pos[0],pos[1]+0.5,pos[2]]}else{p.position};let mut drop=Entity::new(Arc::from("pickup"),Arc::from("Resources/pickups/_Bag_Pickup.prefab"),where_at,1.);drop.item=Some(it);
  let result=self.world.insert(drop).and_then(|n|{created.push(n);self.world.expire_at(n,((now+600.)*1000.) as u64)});if let Err(e)=result{for n in created{self.world.remove(n);}return Err(e);}
 }
 if depleted{if let Err(e)=self.world.retire_until(id,((now+900.)*1000.) as u64){for n in created{self.world.remove(n);}return Err(e);}}else{self.world.get_mut(id).ok_or_else(||err("resource removed"))?.health-=damage;}
 self.world.get_mut(id).ok_or_else(||err("resource removed"))?.harvest_fraction=fraction-base;p.slots=slots;p.last_hit=Some(now);Ok(Outcome::Harvest{amount:received,item:item.into(),depleted})}
 pub fn consume_item(&self,p:&mut Player,slot:u8,now:f64)->io::Result<Outcome>{let item=p.slots.get(&slot).ok_or_else(||err("empty consume slot"))?;let name=item.name.clone();let (hp,food,drink)=match name.as_str(){/*HEAL*/"medkit"=>(45.,0.,0.),"large.medkit"=>(100.,0.,0.),"bandage"=>(5.,0.,0.),"syringe"=>(30.,0.,0.),"cooked.meat"=>(0.,35.,0.),"raw.meat"|"rotten.meat"|"pumpkin"=>(0.,15.,0.),"water.bottle"=>(0.,0.,30.),_=>return Err(err("not consumable"))};if now-p.last_consume<2.||name.contains("medkit")&&now<p.medkit_until||name=="bandage"&&now<p.bandage_until{return Err(err("consume cooldown"));}if hp>0.&&name!="bandage"&&!p.learned.contains(&name){return Err(err("research before use"));}p.health=(p.health+hp).min(100.);p.hunger=(p.hunger+food).min(100.);p.thirst=(p.thirst+drink).min(100.);p.last_consume=now;if name.contains("medkit"){p.medkit_until=now+5./*CONS2*/;}if name=="bandage"{p.bandage_until=now+3.;}let it=p.slots.get_mut(&slot).unwrap();it.amount-=1;if it.amount==0{p.slots.remove(&slot);}Ok(Outcome::Consumed(name))}
 pub fn teleport(&self,p:&mut Player,pos:[f64;3],now:f64)->io::Result<()>{if pos.iter().any(|n|!n.is_finite())||pos[0].abs()>1536.||pos[2].abs()>1536.{return Err(err("teleport"));}p.position=pos;p.native_entries.clear();p.last_move=now;p.move_window=[0.;2];p.move_strikes.clear();p.move_grace=now+1.;p.strict_budget=crate::strict_ac::MotionBudget::new(now);p.air=None;p.last_supported=None;p.open_box=None;p.fall_start=None;p.fall_pending=0.;p.fall_until=0.;Ok(())}
 /// Authorized session-local motion; callers must enforce the verified DEV role.
 pub fn dev_motion(&self,p:&mut Player,m:&mut Move,mode:crate::admin_motion::Mode,now:f64)->io::Result<[f64;3]>{
  if !p.ready||p.health<=0.||!now.is_finite()||now<p.last_move||m.state>7||!m.yaw.is_finite()||m.position.iter().chain(m.direction.iter()).chain(m.velocity.iter()).any(|v|!v.is_finite()||v.abs()>=1e6){return Err(err("invalid DEV movement"));}
  let dt=(now-p.last_move).clamp(0.,if mode.flying(){0.1}else{0.2});let old=p.position;let d=mode.delta(m,p.look,dt);let mut pos=std::array::from_fn(|i|old[i]+d[i]);
  let ground=self.terrain.height(pos[0],pos[2]).ok_or_else(||err("terrain"))?;if pos[0].abs()>1536.||pos[2].abs()>1536.{return Err(err("world bounds"));}
  if mode.flying(){pos[1]=pos[1].clamp(-100.,600.);if !mode.noclip{pos[1]=pos[1].max(ground+0.3);}}
  else{let here=self.terrain.height(old[0],old[2]).ok_or_else(||err("terrain"))?;pos[1]=if old[1]<=here+1.5{ground+0.05}else{m.position[1].clamp(old[1]-9.*dt-0.3,old[1]+9.*dt+0.3).max(ground+0.05)};if self.scene.blocks_move(old,pos)||self.buildings.blocked(&self.world,old,pos){return Err(err("static obstacle"));}}
  self.teleport(p,pos,now)?;p.yaw=m.yaw.rem_euclid(360.);m.position=pos;m.yaw=p.yaw;m.velocity=std::array::from_fn(|i|(pos[i]-old[i])/dt.max(0.001));Ok(pos)
 }
 pub fn landed(&self,p:&mut Player,now:f64)->bool{let pending=std::mem::take(&mut p.fall_pending);if now>p.fall_until||p.health<=0.||pending<=0.{return false;}p.health=(p.health-pending).max(0.);true}
 /// Move the inventory of a defeated player into the original playerloot container exactly once.
 pub fn physics_floor(&self,pos:[f64;3])->Option<f64>{let h=self.terrain.height(pos[0],pos[2])?;let probe=[pos[0],pos[1]+0.1,pos[2]];Some(self.scene.physics_floor(probe).into_iter().chain(self.buildings.loot_floor_below(&self.world,&self.geometry,pos,h)).fold(h,f64::max))}
 pub fn backpack_anchor(&self,pos:[f64;3])->Option<[f64;3]>{Some([pos[0],self.physics_floor(pos)?+0.0/*BAG_REST*/,pos[2]])}
 pub fn vehicle_crosses(&self,a:[f64;3],b:[f64;3],heli:bool)->bool{
  let radius=if heli{0.65}else{0.45};
  [[0.,0.,0.],[0.,0.65,0.],[radius,0.12,0.],[-radius,0.12,0.],[0.,0.12,radius],[0.,0.12,-radius]].into_iter().any(|off|{let from=std::array::from_fn(|i|a[i]+off[i]);let to=std::array::from_fn(|i|b[i]+off[i]);self.scene.physics_crosses(from,to)||self.buildings.physics_crosses(&self.world,&self.geometry,from,to)})
 }
 pub fn drop_dead_loot(&mut self,p:&mut Player,name:&str,now:f64)->io::Result<Option<u32>>{if p.health>0.{return Ok(None);}let pos=self.backpack_anchor(p.position).unwrap_or(p.position);let bag=self.special.spawn_player_loot(&mut self.world,pos,name,&p.slots,now)?;if let Some(id)=bag{eprintln!("BAG spawn: id={id}; player={}; slots={}; position={pos:?}",p.id,p.slots.len());}p.slots.clear();p.queue=Queue::default();p.selected=-1;p.open_box=None;Ok(bag)}
 // Runtime transfers defeated players' inventory to a backpack before respawn. The low-level method preserves slots for tests and administrative use.
 pub fn respawn_local(&self,p:&mut Player,id:u32,pos:[f64;3],now:f64)->io::Result<()>{if p.health>0.{return Err(err("respawn unavailable"));}self.dev_respawn_local(p,id,pos,now)}
 pub fn dev_respawn_local(&self,p:&mut Player,id:u32,pos:[f64;3],now:f64)->io::Result<()>{if id==0||id>=10000{return Err(err("respawn unavailable"));}let dead=p.health<=0.;self.teleport(p,pos,now)?;p.id=id;p.health=100.;if dead{p.hunger=100.;p.thirst=100.;}p.ready=false;p.last_hit=None;p.last_consume=now-10.;p.medkit_until=0.;p.bandage_until=0.;Ok(())}
 pub fn spawn_count(&self)->usize{self.spawns.len()}
 pub fn spawn_position(&self,i:usize)->io::Result<[f64;3]>{let pos=self.spawns.get(i).ok_or_else(||err("spawn index"))?.pos;let y=self.terrain.height(pos[0],pos[2]).ok_or_else(||err("terrain"))?;Ok([pos[0],y+0.3,pos[2]])}
 pub fn yaw(p:&Player)->f64{p.yaw}
 pub fn craft_tick(&self,p:&mut Player,now:f64)->crafting::Result<Option<u32>>{if !p.ready||p.health<=0.{return Err(crafting::Error::Invalid);}let cat=&self.catalog;let slots=&mut p.slots;p.queue.tick(now,self.rate,|n,a,s|{let it=cat.item(n,a,s).ok_or(crafting::Error::Unknown)?;inventory::give(slots,cat,&it,true).map_err(|_|crafting::Error::Delivery)?;Ok(())})}
}
fn is_harvest_tool(name:&str)->bool{let n=name.to_ascii_lowercase();!n.starts_with("building.")&&["hatchet","axe","pickaxe","pick","club","hammer","sickle","machete","knife"].iter().any(|k|n.contains(k))}
fn pickup_model(name:&str)->&'static str{
 for (key,model) in [("assault","Assault Rifle"),("hunting","Hunting Rifle"),("shotgun","Shotgun"),("revolver","Revolver"),("rocket.launcher","Rocket Launcher"),("pickaxe","Pickaxe"),("hatchet","Stone Hatchet"),("axe","Axe"),("bone.club","Bone Club"),("hammer","Hammer"),("torch","Torch"),("wooden.bow","Wooden Bow"),("wooden.spear","Wooden Spear"),("iron.spear","Iron Spear")]{if name.contains(key){return model;}}
 "_Bag"
}
impl Player{pub fn snapshot(&self,now:f64)->Result<Record,Box<dyn std::error::Error>>{let slots:BTreeMap<String,Value>=self.slots.iter().map(|(i,it)|(i.to_string(),json!({"name":it.name,"amount":it.amount,"durability":it.durability,"ammo":it.ammo,"skin":it.skin}))).collect();Ok(json!({"slots":slots,"position":self.position,"selected":self.selected,"coins":self.coins,"health":self.health,"hunger":self.hunger,"thirst":self.thirst,"blueprints":self.learned,"queue":inventory::save_queue(&self.queue,now)?}).as_object().unwrap().clone())}}

#[cfg(test)]mod wildlife_tests{use super::*;use crate::{replicas::{Replicas,Change},network_wire::NetworkWire};
fn root()->std::path::PathBuf{Path::new(env!("CARGO_MANIFEST_DIR")).join("..")}
fn animal(g:&Game)->u32{g.world.iter().find(|e|e.kind.as_ref()=="animal"&&e.prefab.contains("boar_ai")).unwrap().id}
#[test]fn wildlife_death_and_respawn_once(){let mut g=Game::open(&root()).unwrap();let id=animal(&g);let pos=g.world.get(id).unwrap().position;let n=g.world.len();assert!(!g.animal_damage(id,10.,1.).unwrap());assert!(g.animal_damage(id,100.,2.).unwrap());assert!(g.world.get(id).unwrap().animal_dead);assert!(g.animal_damage(id,1.,3.).is_err());let w=NetworkWire::open(&root().join("01_SURVIVAL_1X_7778")).unwrap();let e=g.world.get(id).unwrap();assert!(w.entity(e).is_ok());assert!(w.animal_anim(e,false).is_ok());assert!(w.animal_death(e).is_ok());g.animal_tick(182.);assert!(g.world.get(id).is_none());assert_eq!(g.world.len(),n-1);g.animal_tick(902.);g.animal_tick(903.);assert_eq!(g.world.len(),n);assert!(g.world.iter().any(|e|e.kind.as_ref()=="animal"&&e.position==pos&&!e.animal_dead&&e.id!=id));}
#[test]fn wildlife_harvest_conserves_loot(){let mut g=Game::open(&root()).unwrap();let id=animal(&g);let pos=g.world.get(id).unwrap().position;let mut p=g.spawn_local(1,0,0.).unwrap();p.position=pos;p.ready=true;g.animal_damage(id,100.,0.).unwrap();let expected=g.corpses[&id].items.clone();for i in 1..=5{if g.world.get(id).is_some(){g.animal_harvest(&mut p,id,2.*i as f64).unwrap();}}assert!(g.world.get(id).is_none());assert!(g.animal_harvest(&mut p,id,20.).is_err());for it in expected{assert_eq!(p.slots.values().filter(|v|v.name==it.name).map(|v|v.amount).sum::<u32>(),it.amount);}}
#[test]fn wildlife_leaving_aoi_destroys_old_replica(){let mut w=World::new();let id=w.insert(Entity::new(Arc::from("animal"),Arc::from("boar"),[0.;3],100.)).unwrap();let mut r=Replicas::default();let stable=BTreeSet::new();let p=r.plan(&w,[0.;3],&stable,1).unwrap();assert!(r.commit(p));let p=r.plan(&w,[300.,0.,0.],&stable,1).unwrap();assert_eq!(p.changes(),&[Change::Destroy(id)]);assert!(r.commit(p));let p=r.plan(&w,[0.;3],&stable,1).unwrap();assert_eq!(p.changes(),&[Change::Spawn(id)]);assert!(r.commit(p));assert!(r.plan(&w,[0.;3],&stable,1).unwrap().changes().is_empty());}
}

#[cfg(test)]mod drop_lifecycle_tests{use super::*;#[test]fn dead_loot_only_once(){let root=Path::new(env!("CARGO_MANIFEST_DIR")).join("..");let mut g=Game::open(&root).unwrap();let mut p=g.spawn_local(1,0,0.).unwrap();let old=p.slots.clone();assert!(g.drop_dead_loot(&mut p,"Player",0.).unwrap().is_none());assert_eq!(p.slots,old);p.health=0.;let bag=g.drop_dead_loot(&mut p,"Player",1.).unwrap().unwrap();assert!(p.slots.is_empty());assert_eq!(g.special.boxes[&bag].slots,old);assert!(g.drop_dead_loot(&mut p,"Player",2.).unwrap().is_none());assert_eq!(g.special.boxes[&bag].slots,old);}}

#[cfg(test)]mod hotfix_tests{use super::*;fn root()->std::path::PathBuf{Path::new(env!("CARGO_MANIFEST_DIR")).join("..")}#[test]fn ready_preserves_learned_blueprints(){let mut g=Game::open(&root()).unwrap();let mut p=g.spawn_local(1,0,0.).unwrap();g.dispatch(&mut p,Command{owner:1,action:Action::Ready},0.).unwrap();assert!(p.learned.is_empty());p.learned.insert("pickaxe".into());g.dispatch(&mut p,Command{owner:1,action:Action::Ready},1.).unwrap();assert_eq!(p.learned,BTreeSet::from(["pickaxe".into()]));}#[test]fn spear_can_harvest_carcass(){let mut g=Game::open(&root()).unwrap();let id=g.world.iter().find(|e|e.kind.as_ref()=="animal"&&e.prefab.contains("boar_ai")).unwrap().id;let pos=g.world.get(id).unwrap().position;let mut p=g.spawn_local(1,0,0.).unwrap();p.position=pos;p.slots.insert(24,g.catalog.item("wooden.spear",1,-1).unwrap());g.animal_damage(id,100.,0.).unwrap();assert!(g.animal_harvest(&mut p,id,2.).is_ok());assert_eq!(g.corpses[&id].hits,4);}}

#[cfg(test)]mod launch_kit_game_tests{use super::*;#[test]fn spear_throw_consumes_once_and_creates_pickup(){let root=Path::new(env!("CARGO_MANIFEST_DIR")).join("..");let mut g=Game::open(&root).unwrap();let mut p=g.spawn_local(1,0,0.).unwrap();p.ready=true;p.slots.insert(24,g.catalog.item("wooden.spear",1,-1).unwrap());let origin=[p.position[0],p.position[1]+1.,p.position[2]];let before=g.world.len();assert!(g.launch_spear(&mut p,56,origin,[70.,0.,0.],&[],1.).is_ok());assert!(!p.slots.contains_key(&24));assert_eq!(g.world.len(),before+1);assert!(g.launch_spear(&mut p,55,origin,[70.,0.,0.],&[],2.).is_err());assert_eq!(g.world.len(),before+1);let drop=g.world.iter().find(|e|e.item.as_ref().is_some_and(|i|i.name=="wooden.spear")).unwrap();assert_eq!(drop.item.as_ref().unwrap().durability,8.);}}

#[cfg(test)]mod lootfix_tests{use super::*;#[test]fn external_drop_and_drag_conserve_items(){let root=Path::new(env!("CARGO_MANIFEST_DIR")).join("..");let mut g=Game::open(&root).unwrap();let mut p=g.spawn_local(1,0,0.).unwrap();let mut items=Slots::new();items.insert(0,g.catalog.item("log",5,-1).unwrap());items.insert(30,g.catalog.item("metal.helmet",1,-1).unwrap());let id=g.special.spawn_player_loot(&mut g.world,p.position,"Owner",&items,0.).unwrap().unwrap();p.open_box=Some(id);g.special.drag(id,&mut p.slots,&g.catalog,(true,0),(true,3)).unwrap();assert_eq!(g.special.boxes[&id].slots[&3].amount,5);g.special.drag(id,&mut p.slots,&g.catalog,(true,30),(false,30)).unwrap();assert_eq!(p.slots[&30].name,"metal.helmet");assert!(g.special.drag(id,&mut p.slots,&g.catalog,(true,3),(false,31)).is_err());let before=g.world.len();let outcome=g.drop_box_slot(&p,id,3,1.).unwrap();assert!(matches!(outcome,Outcome::Dropped{amount:5,..}));assert_eq!(g.world.len(),before+1);assert!(g.drop_box_slot(&p,id,3,2.).is_err());assert_eq!(g.world.len(),before+1);assert!(g.special.boxes[&id].slots.is_empty());assert_eq!(g.world.get(id).unwrap().display_name.as_deref(),Some("Owner"));assert!(g.special.empty_crate(&mut g.world,id,3.).unwrap());}}

#[cfg(test)]mod worldfix_tests{use super::*;fn root()->std::path::PathBuf{Path::new(env!("CARGO_MANIFEST_DIR")).join("..")}#[test]fn barrel_damage_once_and_respawn(){let mut g=Game::open(&root()).unwrap();let id=g.world.iter().find(|e|e.kind.as_ref()=="barrel").unwrap().id;let hp=g.world.get(id).unwrap().health;let count=g.world.len();assert!(!g.barrel_damage(id,hp/2.,1.).unwrap());assert_eq!(g.world.get(id).unwrap().health,hp/2.);assert!(g.barrel_damage(id,hp,2.).unwrap());assert_eq!(g.world.get(id).unwrap().health,0.);assert_eq!(g.world.len(),count+1);assert!(g.barrel_damage(id,hp,3.).is_err());assert_eq!(g.world.len(),count+1);g.world.tick(603000,1000);assert_eq!(g.world.get(id).unwrap().health,hp);assert_eq!(g.world.len(),count);}
#[test]fn every_animal_has_health_and_death_packet(){let mut g=Game::open(&root()).unwrap();let w=crate::network_wire::NetworkWire::open(&root().join("01_SURVIVAL_1X_7778")).unwrap();for kind in ["bear_ai","boar_ai","deer_ai"]{let id=g.world.iter().find(|e|e.kind.as_ref()=="animal"&&e.prefab.contains(kind)).unwrap().id;let hp=g.world.get(id).unwrap().health;assert!(!g.animal_damage(id,hp/2.,1.).unwrap());assert!(w.animal_health(g.world.get(id).unwrap()).is_ok());assert!(g.animal_damage(id,hp,2.).unwrap());assert!(w.animal_death(g.world.get(id).unwrap()).is_ok());assert!(g.animal_damage(id,hp,3.).is_err());}}}

#[cfg(test)]mod world_rocket_tests{use super::*;#[test]fn world_rocket_uses_selected_loaded_item(){let root=Path::new(env!("CARGO_MANIFEST_DIR")).join("..");let mut g=Game::open(&root).unwrap();let mut p=g.spawn_local(1,0,0.).unwrap();p.ready=true;let mut origin=p.position;origin[1]+=1.5;assert!(g.launch_world_rocket(&mut p,origin,[0.;3],1.).is_err());let mut item=g.catalog.item("rocket.launcher",1,-1).unwrap();item.ammo=1;p.slots.insert(24,item);let result=g.launch_world_rocket(&mut p,origin,[0.;3],2.).unwrap();assert!(result.2>0.);assert_eq!(p.slots[&24].ammo,0);assert!(g.launch_world_rocket(&mut p,origin,[0.;3],4.).is_err());}}

#[cfg(test)]mod patrol_barrel_tests{
 use super::*;
 fn root()->std::path::PathBuf{Path::new(env!("CARGO_MANIFEST_DIR")).join("..")}
 #[test]fn tools_break_barrel_without_duplicate_loot(){
  let mut g=Game::open(&root()).unwrap();let mut p=g.spawn_local(1,0,0.).unwrap();p.ready=true;
  for name in ["stone.hatchet","axe","pickaxe","bone.club","torch","wooden.spear","iron.spear"]{
   let id=g.world.insert(Entity::new(Arc::from("barrel"),Arc::from("Resources/objects/barrels/Barrel.prefab"),p.position,5.)).unwrap();
   p.slots.insert(24,g.catalog.item(name,1,-1).unwrap());p.last_hit=None;let n=g.world.len();
   assert!(matches!(g.dispatch(&mut p,Command{owner:1,action:Action::Harvest(id)},1.).unwrap(),Outcome::Barrel{entity,depleted:true} if entity==id),"{name}");
   assert_eq!(g.world.get(id).unwrap().health,0.);assert!(g.harvest(&mut p,id,3.).is_err());assert_eq!(g.world.len(),n+1);
  }
 }
 #[test]fn patrol_retains_id_and_health(){
  let mut g=Game::open(&root()).unwrap();g.world=World::new();g.scene=Default::default();g.terrain=Terrain::from_bytes([16384u16.to_le_bytes();4].concat(),2).unwrap();let pos=[0.,g.terrain.height(0.,0.).unwrap(),0.];let id=g.world.insert(Entity::new(Arc::from("animal"),Arc::from("Resources/objects/animals/bear_ai.prefab"),pos,400.)).unwrap();let count=g.world.len();let mut moved=false;
  for i in 0..25{let before=g.world.get(id).unwrap().position;let old=g.world.get(id).unwrap().yaw;moved|=g.patrol_animals(&[pos],i as f64*0.2).contains(&(id,true));let e=g.world.get(id).unwrap();assert_eq!(e.health,400.);assert!(distance(e.position,before)<=0.32);assert!(((e.yaw-old+180.).rem_euclid(360.)-180.).abs()<=49.);assert!(distance(e.position,pos)<7.);assert_eq!(g.world.len(),count);}
  assert!(moved);assert!(g.animal_patrol.contains_key(&id));
 }
 #[test]fn wildlife_five_meter_reaction_and_small_steps(){
  let mut g=Game::open(&root()).unwrap();g.world=World::new();g.scene=Default::default();g.terrain=Terrain::from_bytes([16384u16.to_le_bytes();4].concat(),2).unwrap();
  let pos=[0.,g.terrain.height(0.,0.).unwrap(),0.];let id=g.world.insert(Entity::new(Arc::from("animal"),Arc::from("Resources/objects/animals/bear_ai.prefab"),pos,400.)).unwrap();
  let target=[0.,pos[1],4.8];let far=[0.,pos[1],5.1];
  g.patrol_animals_with_targets(&[far],&[far],0.05);assert_ne!(g.animal_patrol[&id].1,far);
  g.world.relocate(id,pos).unwrap();g.world.orient(id,[0.,0.,0.,1.]).unwrap();g.animal_patrol.remove(&id);
  for i in 1..=12{let before=g.world.get(id).unwrap().position;g.patrol_animals_with_targets(&[target],&[target],i as f64*0.05);let after=g.world.get(id).unwrap().position;assert!(distance(before,after)<=0.25);assert_eq!(g.world.len(),1);assert_eq!(g.world.get(id).unwrap().health,400.);}
  assert_eq!(g.animal_patrol[&id].1,target);assert!(distance(g.world.get(id).unwrap().position,target)<distance(pos,target));
 }

}

#[cfg(test)]mod hq_ore_tests{use super::*;
fn game()->Game{Game::open(&Path::new(env!("CARGO_MANIFEST_DIR")).join("..")).unwrap()}
fn count(p:&Player)->u32{p.slots.values().filter(|i|i.name=="hq.metal.ore").map(|i|i.amount).sum()}
#[test]fn hq_only_at_depletion_and_scaled(){let mut g=game();let mut p=g.spawn_local(1,0,0.).unwrap();p.ready=true;for (rate,expected) in [(1.,1),(10.,10),(100.,100)]{g.rate=rate;p.slots.insert(24,g.catalog.item("pickaxe",1,-1).unwrap());p.last_hit=None;let before=count(&p);let id=g.world.insert(Entity::new(Arc::from("ore"),Arc::from("metal_ore.prefab"),p.position,25.)).unwrap();assert!(matches!(g.harvest(&mut p,id,1.).unwrap(),Outcome::Harvest{depleted:false,..}));assert_eq!(count(&p),before);assert!(matches!(g.harvest(&mut p,id,3.).unwrap(),Outcome::Harvest{depleted:true,..}));assert_eq!(count(&p),before+expected);assert!(g.harvest(&mut p,id,5.).is_err());assert_eq!(count(&p),before+expected);}}
#[test]fn hq_overflow_preserved_and_nonmetal_excluded(){let mut g=game();let mut p=g.spawn_local(1,0,0.).unwrap();p.ready=true;g.rate=10.;let cap=g.catalog.items["log"].stack;for i in 0..30{p.slots.insert(i,g.catalog.item("log",cap,-1).unwrap());}p.slots.insert(24,g.catalog.item("pickaxe",1,-1).unwrap());let id=g.world.insert(Entity::new(Arc::from("ore"),Arc::from("metal_ore.prefab"),p.position,5.)).unwrap();g.harvest(&mut p,id,1.).unwrap();assert_eq!(count(&p),0);let dropped=|g:&Game|g.world.iter().filter_map(|e|e.item.as_ref()).filter(|i|i.name=="hq.metal.ore").map(|i|i.amount).sum::<u32>();assert_eq!(dropped(&g),10);assert!(g.harvest(&mut p,id,3.).is_err());let stone=g.world.insert(Entity::new(Arc::from("ore"),Arc::from("stone_ore.prefab"),p.position,5.)).unwrap();g.harvest(&mut p,stone,4.).unwrap();assert_eq!(dropped(&g),10);}}

#[cfg(test)]mod game_charge_tests{use super::*;use crate::network_wire::NetworkWire;
 #[test]fn virtual_charge_consumes_once_and_is_not_loot(){
  let root=Path::new(env!("CARGO_MANIFEST_DIR")).join("..");let mut g=Game::open(&root).unwrap();g.world=World::new();g.scene=Default::default();g.terrain=Terrain::from_bytes([16384u16.to_le_bytes();4].concat(),2).unwrap();
  let mut p=g.spawn_local(1,0,0.).unwrap();p.position=[0.,g.terrain.height(0.,0.).unwrap()+0.3,0.];p.ready=true;
  p.slots.insert(24,g.catalog.item("explosive.charge",2,-1).unwrap());let origin=[0.,p.position[1]+1.,0.];
  let id=g.place_game_charge(&mut p,origin,[0.,0.,0.],1.).unwrap();assert_eq!(p.slots[&24].amount,1);assert!(g.place_game_charge(&mut p,origin,[0.,0.,0.],1.).is_err());assert_eq!(p.slots[&24].amount,1);
  let e=g.world.get(id).unwrap();assert_eq!(e.kind.as_ref(),"game_charge");assert!(NetworkWire::open(&root.join("01_SURVIVAL_1X_7778")).unwrap().entity(e).is_ok());assert!(g.pickup(&mut p,id,2.).is_err());assert!(g.world.remove(id).is_some());
 }
}

#[cfg(test)]mod reduced_wildlife_tests{use super::*;
 #[test]fn default_map_has_one_quarter_wildlife_and_all_crates(){
  let g=Game::open(&Path::new(env!("CARGO_MANIFEST_DIR")).join("..")).unwrap();
  let mut counts=BTreeMap::<String,usize>::new();
  for e in g.world.iter().filter(|e|e.kind.as_ref()=="animal"){*counts.entry(e.prefab.to_string()).or_default()+=1;}
  assert_eq!(counts.values().sum::<usize>(),121);
  for (name,count) in [("boar",55),("deer",44),("bear",22)]{assert_eq!(counts[&format!("Resources/objects/animals/{name}_ai.prefab")],count);}
  assert_eq!(g.world.iter().filter(|e|e.kind.as_ref()=="crate").count(),39);
 }
}

#[cfg(test)]mod death_loot_once_tests{use super::*;#[test]fn repeated_dead_loot_does_not_create_second_bag(){let root=std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");let mut g=Game::open(&root).unwrap();let mut p=g.spawn_local(1,0,0.).unwrap();p.health=0.;let expected=p.slots.clone();let id=g.drop_dead_loot(&mut p,"Test",1.).unwrap().unwrap();assert!(p.slots.is_empty());for i in 2..10{assert!(g.drop_dead_loot(&mut p,"Test",i as f64).unwrap().is_none());}assert_eq!(g.special.boxes[&id].slots,expected);assert_eq!(g.world.iter().filter(|e|e.kind.as_ref()=="player_backpack").count(),1);}}

#[cfg(test)]mod item_hp_regression{use super::*;
 fn root()->std::path::PathBuf{Path::new(env!("CARGO_MANIFEST_DIR")).join("..")}
 fn game()->Game{Game::open(&root()).unwrap()}
 #[test]fn item_hp_regression_tool_balance(){for (tool,hp) in [("stone.hatchet",0.2),("pickaxe",0.4),("axe",0.4)]{for grade in 0..3{assert_eq!(Game::structure_damage_value(tool,"piece",grade),Some(hp));}for kind in ["furnace","storage_box","storage_box_large"]{assert_eq!(Game::structure_damage_value(tool,kind,0),Some(20.));}for kind in ["workbench","cupboard"]{assert_eq!(Game::structure_damage_value(tool,kind,0),Some(hp));}}assert_eq!(Game::structure_damage_value("building.hammer","furnace",0),None);}
 #[test]fn item_hp_regression_reconnect_and_heal(){let g=game();let mut p=g.spawn_local(1,0,0.).unwrap();p.ready=true;p.health=37.;let saved=p.snapshot(1.).unwrap();let mut q=g.restore_local(2,0,2.,&saved).unwrap();g.prepare_login(&mut q,0,2.).unwrap();assert_eq!(q.health,37.);q.ready=true;q.learned.insert("medkit".into());q.slots.insert(24,g.catalog.item("medkit",1,-1).unwrap());g.consume_item(&mut q,24,3.).unwrap();assert_eq!(q.health,87.);let w=crate::network_wire::NetworkWire::open(&root().join("01_SURVIVAL_1X_7778")).unwrap();assert!(w.initialize(&q).unwrap().contains(&w.health(&q).unwrap()));assert!(w.initialize(&q).unwrap().contains(&w.protection(&q).unwrap()));assert_eq!(q.snapshot(3.).unwrap()["health"],87.);}
 #[test]fn item_hp_regression_deployable_damage_persist_and_spill(){let mut g=game();g.world=World::new();g.scene=Default::default();g.special.boxes.clear();let mut p=g.spawn_local(1,0,0.).unwrap();p.ready=true;p.selected=0;let id=g.special.spawn_owned(&mut g.world,"furnace",p.position,0.,"ABC").unwrap();for (i,(tool,hp)) in [("stone.hatchet",20.),("pickaxe",20.),("axe",20.)].into_iter().enumerate(){p.slots.insert(24,g.catalog.item(tool,1,-1).unwrap());let before=g.world.get(id).unwrap().health;assert!(!g.hit_structure(&mut p,id,10.+i as f64*10.).unwrap());assert_eq!(g.world.get(id).unwrap().health,before-hp);}let hp=g.world.get(id).unwrap().health;let saved=g.special.snapshot(&g.world,40.);g.special.restore(&mut g.world,&g.catalog,&saved).unwrap();let id=g.world.iter().find(|e|e.kind.as_ref()=="furnace").unwrap().id;assert_eq!(g.world.get(id).unwrap().health,hp);g.special.boxes.get_mut(&id).unwrap().slots.insert(0,g.catalog.item("log",5,-1).unwrap());assert!(g.special.damage_deployable(&mut g.world,id,100.,50.).unwrap());assert!(g.world.get(id).is_none());assert!(g.special.boxes.values().any(|b|b.slots.values().any(|x|x.name=="log"&&x.amount==5)));}
 #[test]fn item_hp_regression_wall_surface(){let g=game();let prefab="Resources/construction/wall_wood.prefab";let f=g.geometry.surface_hit(prefab,[0.;3],0.,1.,[0.,1.,-2.],[0.,1.,2.]).unwrap();let r=g.geometry.surface_hit(prefab,[0.;3],0.,1.,[0.,1.,2.],[0.,1.,-2.]).unwrap();assert!((0.2..0.8).contains(&f));assert!((0.2..0.8).contains(&r));assert!(g.geometry.surface_hit(prefab,[0.;3],0.,1.,[10.,1.,-2.],[10.,1.,2.]).is_none());}
}

#[cfg(test)]mod movement_evidence_tests{use super::*;
 #[test]fn normal_jump_and_fall_are_accepted(){let mut a=AirState::new(0.,0.,0.);for i in 1..=18{let t=i as f64*0.1;assert_eq!(a.observe(5.5*t-4.9*t*t,t,0.1),None);} }
 #[test]fn high_jump_detected_from_positions(){let mut a=AirState::new(0.,0.,0.);let mut reason=None;for i in 1..=10{reason=a.observe(i as f64*0.7,i as f64*0.1,0.1);if reason.is_some(){break;}}assert_eq!(reason,Some("jump height"));}
 #[test]fn slow_unsupported_ascent(){let mut a=AirState::new(0.,0.,0.);let mut reason=None;for i in 1..=30{reason=a.observe(i as f64*0.2,i as f64*0.2,0.2);if reason.is_some(){break;}}assert_eq!(reason,Some("unsupported ascent"));}
 #[test]fn hover_and_long_fall_distinguished(){let mut a=AirState::new(0.,10.,10.);let mut b=AirState::new(0.,100.,100.);let mut result=None;for i in 1..=60{let t=i as f64*0.1;assert_eq!(b.observe(100.-t*t,t,0.1),None);if result.is_none(){result=a.observe(10.,t,0.1);}}assert_eq!(result,Some("unsupported hover"));}
}

// ALL_DMG_TIER

// C4_CUPBOARD

// HARV_NODE

// HARV_NODE

/*MELEEHP*/fn melee_hp(t:&str)->Option<f64>{match t{"stone.hatchet"=>Some(5.),"axe"=>Some(7.),"pickaxe"=>Some(10.),_=>None}}
