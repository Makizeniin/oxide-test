//! Outbound packets derived from the SOLO manifest and serializers.
use crate::{gameplay::Player,session::Move,world::Entity};
use revoked_core::{crafting::{Job,Slots},wire::{self,Value as V}};
use serde::Deserialize;
use std::{collections::{BTreeMap},io,path::Path};
fn invalid(_:wire::Error)->io::Error{io::Error::new(io::ErrorKind::InvalidData,"wire encoding")}
fn text(s:&str)->V{V::String(Some(s.into()))}
fn int(n:impl Into<i64>)->V{V::I(n.into())}
#[derive(Deserialize)]struct Component{index:u8,class:String}
#[derive(Deserialize)]struct Rpc{class:String,kind:String,hash:u16,fields:Vec<[String;2]>}
#[derive(Deserialize)]struct Protocol{scene:String,components:Vec<Component>,remote_calls:BTreeMap<String,Rpc>}
#[derive(Deserialize)]struct Prefab{asset_id:u32,components:Vec<String>}
#[derive(Deserialize)]struct Resources{prefabs:BTreeMap<String,Prefab>}
/// Targeted vehicle RPCs are only sent to the controlling connection.
pub struct SeatTransition{pub owner:Vec<Vec<u8>>,pub observer:Vec<Vec<u8>>}
pub struct NetworkWire{protocol:Protocol,resources:Resources,lucky:Vec<Vec<u8>>}
fn read<T:serde::de::DeserializeOwned>(p:&Path)->io::Result<T>{serde_json::from_reader(std::io::BufReader::new(std::fs::File::open(p)?)).map_err(io::Error::other)}
impl NetworkWire{
 pub fn open(dir:&Path)->io::Result<Self>{Ok(Self{protocol:read(&dir.join("protocol_manifest.json"))?,resources:{let mut r:Resources=read(&dir.join("resource_world.json"))?;let extra:Resources=read(&dir.join("entity_manifest.json"))?;for(k,v)in extra.prefabs{r.prefabs.entry(k).or_insert(v);}r},lucky:lucky_objects(dir)})}
 pub fn scene(&self)->&str{&self.protocol.scene}
 pub fn lucky_spawns(&self)->&[Vec<u8>]{&self.lucky}
 pub fn rpc(&self,id:u32,key:&str,args:&[V])->io::Result<Vec<u8>>{
  let spec=self.protocol.remote_calls.get(key).ok_or_else(||io::Error::other("unknown RPC"))?;
  if id==0||spec.kind=="Command"||spec.fields.len()!=args.len(){return Err(io::Error::other("invalid RPC"));}
  let class=spec.class.rsplit('.').next().unwrap_or(&spec.class);
  let c=self.protocol.components.iter().find(|c|c.class==class).ok_or_else(||io::Error::other("unknown component"))?;
  let mut payload=Vec::new();for (field,v) in spec.fields.iter().zip(args){payload.extend(wire::encode(&field[0],v).map_err(invalid)?);}
  let mut b=wire::varuint(id.into());b.push(c.index);b.extend(spec.hash.to_le_bytes());b.extend(wire::blob(Some(&payload)).map_err(invalid)?);Ok(wire::message("Mirror.RpcMessage",&b))
 }
 pub fn slot(&self,id:u32,slots:&Slots,slot:u8)->io::Result<Vec<u8>>{
  let args=match slots.get(&slot){Some(it)=>[text(&it.name),int(it.amount),V::Float(it.durability),int(it.ammo),int(it.skin),int(slot)],None=>[text("null"),int(0),V::Float(-1.),int(-1),int(-1),int(slot)]};self.rpc(id,"Oxide.PlayerInventory$$TargetUpdateItemHolder",&args)
 }
 pub fn slot_delta(&self,id:u32,old:&Slots,new:&Slots)->io::Result<Vec<Vec<u8>>>{
  (0..34).filter(|i|old.get(i)!=new.get(i)).map(|i|{
   match (old.get(&i),new.get(&i)){
    (Some(a),Some(b)) if a.name==b.name&&a.amount==b.amount&&a.skin==b.skin=>self.rpc(id,"Oxide.PlayerInventory$$RpcUpdateItemProperties",&[int(i),V::Float(b.durability),int(b.ammo)]),
    _=>self.slot(id,new,i),
   }
  }).collect()
 }
 pub fn equipped(&self,p:&Player)->io::Result<Vec<u8>>{self.rpc(p.id,"Oxide.PlayerInventory$$RpcEquipItem",&[int(p.selected)])}
 pub fn force_position(&self,p:&Player)->io::Result<Vec<u8>>{self.rpc(p.id,"Oxide.PlayerManager$$RpcForcePosition",&[V::Floats(p.position.map(|v|v as f32).to_vec())])}
 pub fn moved(&self,id:u32,m:&Move)->io::Result<Vec<u8>>{let mut fields=[0.;10];for (dst,src) in fields.iter_mut().zip(m.position.into_iter().chain(m.direction).chain(m.velocity).chain([m.yaw])){*dst=src as f32;}self.rpc(id,"Oxide.CCDrivenController$$RpcFixedMove",&[V::Move{state:m.state,fields}])}
 pub fn blueprints(&self,p:&Player)->io::Result<Vec<u8>>{self.rpc(p.id,"PlayerBlueprints$$RpcUpdateTechTree",&[V::Strings(Some(p.learned.iter().map(|s|Some(s.clone())).collect()))])}
 pub fn purchased_items(&self,p:&Player,cat:&crate::inventory::Catalog)->io::Result<Vec<u8>>{self.rpc(p.id,"PlayerBlueprints$$RpcSetPurchasedItems",&[V::Strings(Some(cat.items.keys().cloned().map(Some).collect()))])}
 pub fn chat(&self,id:u32,name:&str,message:&str)->io::Result<Vec<u8>>{self.rpc(id,"Oxide.PlayerManager$$RpcSay",&[text(name),text(message)])}
 pub fn global_chat(&self,name:&str,message:&str)->io::Result<Vec<u8>>{
  let spec=self.protocol.remote_calls.get("Oxide.GameController$$RpcSay").ok_or_else(||io::Error::other("missing scene chat RPC"))?;
  let mut payload=wire::string(Some(name)).map_err(invalid)?;payload.extend(wire::string(Some(message)).map_err(invalid)?);
  // GameController is component 0 on the scene object, not a player component.
  self.raw_rpc(1000000,0,spec.hash,&payload)
 }
 pub fn server_chat(&self,id:u32,message:&str)->io::Result<Vec<u8>>{self.chat(id,"Server",&server_notice(message))}
 pub fn game_time(&self,id:u32,hour:f64)->io::Result<Vec<u8>>{self.rpc(id,"Oxide.PlayerManager$$TargetSyncTime",&[int(2026),int(10),int(17),V::Float(hour as f32),int(0)])}
 pub fn player_death_state(&self,id:u32,dead:bool)->io::Result<Vec<u8>>{
  let index=self.protocol.components.iter().find(|c|c.class=="PlayerDeathHandler").ok_or_else(||io::Error::other("missing player death component"))?.index;
  let mut c=0u64.to_le_bytes().to_vec();c.extend(wire::varuint(1));c.push(u8::from(dead));let mut state=wire::varuint(1u64<<index);state.push(c.len() as u8);state.extend(c);let mut b=wire::varuint(id.into());b.extend(wire::blob(Some(&state)).map_err(invalid)?);Ok(wire::message("Mirror.EntityStateMessage",&b))
 }
 pub fn player_death(&self,p:&Player,killer:&str,weapon:&str,distance:f32,hitbox:i64)->io::Result<Vec<Vec<u8>>>{
  let pos=p.position.map(|x|x as f32).to_vec();Ok(vec![self.player_death_state(p.id,true)?,self.rpc(p.id,"Oxide.PlayerDeathHandler$$RpcOnDeath",&[V::Float(0.),text(killer),text(weapon),V::Float(distance),int(hitbox),V::Floats(vec![0.;3]),V::Floats(pos)])?])
 }
 pub fn health(&self,p:&Player)->io::Result<Vec<u8>>{self.rpc(p.id,"Oxide.PlayerVitals$$RpcSetHealth",&[V::Float(p.health)])}
 /// PlayerManager's display name follows the safe-zone SyncVar (bit 9).
 pub fn display_name_delta(&self,id:u32,name:&str)->io::Result<Vec<u8>>{if name.len()>128{return Err(io::Error::other("name too long"));}let i=self.protocol.components.iter().find(|c|c.class=="PlayerManager").ok_or_else(||io::Error::other("missing player manager"))?.index;self.sync_delta(id,i,1<<10,&wire::string(Some(name)).map_err(invalid)?)}
 pub fn safe_zone(&self,id:u32,safe:bool)->io::Result<Vec<u8>>{let i=self.protocol.components.iter().find(|c|c.class=="PlayerManager").ok_or_else(||io::Error::other("missing player manager"))?.index;self.sync_delta(id,i,1<<9,&[u8::from(safe)])}
 pub fn protection(&self,p:&Player)->io::Result<Vec<u8>>{/*COLDAPK*/let armor=crate::pvp::protection(p).0;let mut cold=0f32;let mut rad=0f32;for s in 30u8..34{if let Some(i)=p.slots.get(&s){cold+=match i.name.as_str(){"wooden.helmet"|"metal.helmet"|"wooden.sandals"|"metal.boots"=>0.1,"leather.boots"|"metal.chestplate"|"metal.leggings"=>0.2,"bone.helmet"|"wooden.leggings"=>0.3,"wood.chestplate"|"bone.chestplate"=>0.4,"leather.helmet"|"leather.leggings"|"santa.hat"|"pumpkin.head"|"witch.hat"|"elf.hat"=>0.5,"leather.chestplate"|"hazmat"=>0.8,_=>0.};if i.name=="hazmat"{rad=0.5;}}}self.rpc(p.id,"Oxide.PlayerEquipment$$RpcUpdateProtection",&[int(armor),V::Float(rad),V::Float(cold)])}
 pub fn crafter_boost(&self,id:u32,v:f32)->io::Result<Vec<u8>>{let i=self.protocol.components.iter().find(|c|c.class=="PlayerCrafter").ok_or_else(||io::Error::other("missing crafter"))?.index;self.sync_delta(id,i,1,&v.to_le_bytes())}
 pub fn metabolism(&self,p:&Player,level:f32,poison:f32)->io::Result<Vec<u8>>{self.rpc(p.id,"Oxide.PlayerVitals$$RpcSetMetabolism",&[V::Float(20.),V::Float(level),V::Float(poison)])}
 pub fn vitals(&self,p:&Player)->io::Result<Vec<u8>>{self.rpc(p.id,"Oxide.PlayerVitals$$RpcSetStats",&[V::Float(p.health),V::Float(p.hunger),V::Float(p.thirst)])}
 fn raw_rpc(&self,id:u32,component:u8,hash:u16,payload:&[u8])->io::Result<Vec<u8>>{let mut b=wire::varuint(id.into());b.push(component);b.extend(hash.to_le_bytes());b.extend(wire::blob(Some(payload)).map_err(invalid)?);Ok(wire::message("Mirror.RpcMessage",&b))}
 /// SOLO sleeping bag list: two Mirror length-prefixed arrays.
 pub fn sleeping_bags(&self,id:u32,bags:&[(u32,[f64;3])])->io::Result<Vec<u8>>{
  let mut payload=wire::varuint(bags.len() as u64+1);
  for (net,_) in bags{payload.extend(wire::varuint((*net).into()));}
  payload.extend(wire::varuint(bags.len() as u64+1));
  for (_,pos) in bags{for n in pos{if !n.is_finite(){return Err(io::Error::other("invalid sleeping bag position"));}payload.extend((*n as f32).to_le_bytes());}}
  let spec=self.protocol.remote_calls.get("Oxide.PlayerDeathHandler$$RpcShowSleepingBags").ok_or_else(||io::Error::other("missing sleeping bag RPC"))?;
  let c=self.protocol.components.iter().find(|c|c.class=="PlayerDeathHandler").ok_or_else(||io::Error::other("missing respawn component"))?;
  self.raw_rpc(id,c.index,spec.hash,&payload)
 }
 pub fn lucky_next(&self,id:u32,comp:u8,secs:f32)->io::Result<Vec<u8>>{self.raw_rpc(id,comp,15634,&secs.to_le_bytes())}
 pub fn lucky_lock(&self,id:u32,comp:u8,locked:bool,n:i64)->io::Result<Vec<u8>>{let mut p=vec![u8::from(locked)];p.extend(wire::varint(n));self.raw_rpc(id,comp,11741,&p)}
 pub fn lucky_angle(&self,id:u32,a:f32)->io::Result<Vec<u8>>{self.sync_delta(id,0,1,&a.to_le_bytes())}
 pub fn lucky_win(&self,id:u32,comp:u8)->io::Result<Vec<u8>>{self.raw_rpc(id,comp,32300,&[])}
 pub fn door_state(&self,e:&Entity,opened:bool)->io::Result<Vec<u8>>{let i=self.real_piece_component(e,"Door")?;self.raw_rpc(e.id,i,10908,&[u8::from(opened)])}
 fn component(&self,e:&Entity,name:&str)->io::Result<u8>{self.resources.prefabs.get(e.prefab.as_ref()).and_then(|p|p.components.iter().position(|c|c.rsplit('.').next()==Some(name))).and_then(|i|u8::try_from(i).ok()).ok_or_else(||io::Error::other("missing prefab component"))}
 // SOLO config.HIDDEN_PIECE_SHIFT: these prefabs have a hidden BuildingPiece
 // at index 1, shifting later components by one relative to the asset manifest.
 fn real_piece_component(&self,e:&Entity,name:&str)->io::Result<u8>{let i=self.component(e,name)?;let p=self.resources.prefabs.get(e.prefab.as_ref()).ok_or_else(||io::Error::other("missing prefab"))?;let low=e.prefab.to_ascii_lowercase();let hidden=!p.components.iter().any(|c|c.rsplit('.').next()==Some("BuildingPiece"))&&!["furnace","campfire","anvil","cauldron","storage_box","gate","quarry","copter","buggy"].iter().any(|k|low.contains(k));Ok(i+u8::from(hidden&&i>=1))}
 fn sync_delta(&self,id:u32,i:u8,mask:u64,data:&[u8])->io::Result<Vec<u8>>{let mut c=0u64.to_le_bytes().to_vec();c.extend(wire::varuint(mask));c.extend(data);let mut state=wire::varuint(1u64<<i);state.push(c.len() as u8);state.extend(c);let mut b=wire::varuint(id.into());b.extend(wire::blob(Some(&state)).map_err(invalid)?);Ok(wire::message("Mirror.EntityStateMessage",&b))}
 pub fn lock_delta(&self,e:&Entity,coded:bool,locked:bool)->io::Result<Vec<u8>>{self.sync_delta(e.id,self.real_piece_component(e,"Lock")?,3,&lock_fields(coded,locked))}
 pub fn lock_state(&self,e:&Entity,coded:bool,locked:bool,mount:bool)->io::Result<Vec<Vec<u8>>>{let mut out=self.lock_quiet(e,coded,locked,mount)?;out.push(self.raw_rpc(e.id,self.real_piece_component(e,"Lock")?,2612,&[u8::from(locked)])?);Ok(out)}
 // Exact candidate RPC set from Python config; keep authoritative lock state throughout.
 pub fn python_lock_visual(&self,e:&Entity,coded:bool,locked:bool,mount:bool)->io::Result<Vec<Vec<u8>>>{let comp=self.real_piece_component(e,"Lock")?;let mut out=vec![self.lock_delta(e,coded,locked)?];if mount{let payload=wire::string(Some(if coded{"codelock"}else{"keylock"})).map_err(invalid)?;for hash in [28751,4160,30804]{out.push(self.raw_rpc(e.id,comp,hash,&payload)?);}}for hash in [2612,43513,42501]{out.push(self.raw_rpc(e.id,comp,hash,&[u8::from(locked)])?);}out.push(self.lock_delta(e,coded,locked)?);Ok(out)}
 pub fn lock_quiet(&self,e:&Entity,coded:bool,locked:bool,mount:bool)->io::Result<Vec<Vec<u8>>>{let comp=self.real_piece_component(e,"Lock")?;let mut out=vec![self.lock_delta(e,coded,if mount{false}else{locked})?];if mount{out.push(self.raw_rpc(e.id,comp,28751,&wire::string(Some(if coded{"codelock"}else{"keylock"})).map_err(invalid)?)?);out.push(self.lock_delta(e,coded,locked)?);}Ok(out)}
 pub fn door_delta(&self,e:&Entity,opened:bool)->io::Result<Vec<u8>>{self.sync_delta(e.id,self.real_piece_component(e,"Door")?,1,&[u8::from(opened)])}
 pub fn cupboard_hud(&self,id:u32,allowed:bool,blocked:bool)->io::Result<Vec<u8>>{self.cupboard_hud_full(id,allowed,blocked,0)}
 pub fn cupboard_hud_full(&self,id:u32,allowed:bool,blocked:bool,minutes:u32)->io::Result<Vec<u8>>{let mut data=vec![u8::from(allowed),u8::from(blocked)];data.extend((minutes as f32).to_le_bytes());self.sync_delta(id,4,0x70,&data)}
 pub fn cupboard_state(&self,e:&Entity,state:crate::special::CupState)->io::Result<Vec<u8>>{let mut data=(state.0 as f32).to_le_bytes().to_vec();for c in state.1{data.extend(wire::varint(i64::from(c)));}self.sync_delta(e.id,self.real_piece_component(e,"Cupboard")?,15,&data)}
 pub fn player_list(&self,rows:&[(String,String)])->io::Result<Vec<u8>>{self.player_list_component(rows,2)}
 pub fn player_list_component(&self,rows:&[(String,String)],component:u8)->io::Result<Vec<u8>>{let mut p=Vec::new();for i in 0..4{p.extend(wire::varuint(rows.len() as u64+1));for (id,name) in rows{match i{0=>p.extend(wire::string(Some(id)).map_err(invalid)?),1=>p.extend(wire::string(Some(name)).map_err(invalid)?),2=>p.push(0),_=>p.extend(wire::varint(crate::gameplay::DEFAULT_LEVEL.into()))}}}self.raw_rpc(1000000,component,37914,&p)}
 pub fn loot_panel(&self,id:u32,target:u32,b:&crate::special::BoxState,cat:&crate::inventory::Catalog)->io::Result<Vec<u8>>{let mut payload=wire::string(Some(b.panel)).map_err(invalid)?;for field in 0..5{payload.extend(wire::varuint(u64::from(b.capacity)+1));for i in 0..b.capacity{let it=b.slots.get(&i);if field==2{payload.extend(it.map(|v|v.durability).unwrap_or(-1.).to_le_bytes());}else{let n=match field{0=>it.and_then(|v|cat.items.get(&v.name)).map(|d|d.id).unwrap_or(-1),1=>it.map(|v|v.amount as i32).unwrap_or(0),3=>it.map(|v|v.ammo).unwrap_or(-1),4=>it.map(|v|v.skin).unwrap_or(0),_=>unreachable!()};payload.extend(wire::varint(n.into()));}}}payload.extend(wire::varuint(target.into()));self.raw_rpc(id,8,14304,&payload)}
 pub fn backpack_name(&self,e:&Entity)->io::Result<Vec<u8>>{if e.kind.as_ref()!="player_backpack"{return Err(io::Error::other("not backpack"));}let i=self.component(e,"NetworkName")?;let data=wire::string(Some(e.display_name.as_deref().unwrap_or("Backpack"))).map_err(invalid)?;let mut state=wire::varuint(1u64<<i);state.push(u8::try_from(data.len()).map_err(io::Error::other)?);state.extend(data);let mut b=wire::varuint(e.id.into());b.extend(wire::blob(Some(&state)).map_err(invalid)?);Ok(wire::message("Mirror.EntityStateMessage",&b))}
 pub fn loot_slot(&self,id:u32,b:&crate::special::BoxState,i:u8)->io::Result<Vec<u8>>{let args=match b.slots.get(&i){Some(it)=>[text(&it.name),int(it.amount),V::Float(it.durability),int(it.ammo),int(it.skin),int(i)],None=>[text("null"),int(0),V::Float(-1.),int(-1),int(-1),int(i)]};self.rpc(id,"Oxide.PlayerLoot$$TargetUpdateItemHolder",&args)}
 pub fn team_data(&self,id:u32,team:Option<&crate::teams::Team>)->io::Result<Vec<u8>>{let mut p=vec![u8::from(team.is_some())];let (name,leader)=team.map(|t|(t.name.as_str(),t.leader.as_str())).unwrap_or(("",""));p.extend(wire::string(Some(name)).map_err(invalid)?);p.extend(wire::string(Some(leader)).map_err(invalid)?);if let Some(t)=team{let ordered=t.ordered();p.extend(wire::varuint(ordered.len() as u64+1));for a in &ordered{p.extend(wire::string(Some(a)).map_err(invalid)?);}p.extend(wire::varuint(ordered.len() as u64+1));for a in &ordered{p.extend(wire::string(Some(t.members.get(*a).map(String::as_str).unwrap_or(a))).map_err(invalid)?);}p.extend(wire::varuint(ordered.len() as u64+1));for _ in ordered{p.extend(crate::gameplay::DEFAULT_LEVEL.to_le_bytes());}}else{p.extend([0,0,0]);}self.raw_rpc(id,17,38425,&p)}
 /*TURRET1*/pub fn comp_rpc_both(&self,e:&Entity,comp:&str,sig:&str,payload:&[u8])->io::Result<Vec<Vec<u8>>>{let h=wire::stable_hash(sig) as u16;let mut idx=vec![self.component(e,comp)?];if let Ok(r)=self.real_piece_component(e,comp){if !idx.contains(&r){idx.push(r);}}idx.into_iter().map(|i|self.raw_rpc(e.id,i,h,payload)).collect()}
 /*FIRE5*/pub fn comp_rpc_all(&self,e:&Entity,sig:&str,payload:&[u8])->io::Result<Vec<Vec<u8>>>{let h=wire::stable_hash(sig) as u16;let n=self.resources.prefabs.get(e.prefab.as_ref()).map_or(6,|p|p.components.len()+2);(0..n).map(|i|self.raw_rpc(e.id,i as u8,h,payload)).collect()}
 /*LAMP1*/pub fn lamp_state(&self,e:&Entity,on:bool)->io::Result<Vec<u8>>{self.sync_delta(e.id,self.component(e,"Lamp")?,1,&[u8::from(on)])}
 pub fn snow_status(&self,e:&Entity,status:i64)->io::Result<Vec<u8>>{self.sync_delta(e.id,self.component(e,"SnowMachine")?,1,&wire::varint(status))}
 pub fn fireworks_anim(&self,e:&Entity)->io::Result<Vec<u8>>{self.raw_rpc(e.id,self.component(e,"Fireworks")?,wire::stable_hash("System.Void Oxide.Fireworks::RpcStartFireworks()") as u16,&[])}
 pub fn vending_state(&self,e:&Entity,active:bool)->io::Result<Vec<u8>>{self.sync_delta(e.id,self.component(e,"VendingMachine")?,1,&[u8::from(active)])}
 /// Full Mirror SyncData snapshot: position and uncompressed Euler rotation.
 pub fn animal_transform(&self,e:&Entity)->io::Result<Vec<u8>>{
  if e.kind.as_ref()!="animal"||e.animal_dead||e.id==0||!e.position.iter().all(|v|v.is_finite()&&v.abs()<=1e6)||!e.yaw.is_finite(){return Err(io::Error::other("invalid wildlife transform"));}
  let mut payload=vec![0x77];
  for x in e.position.into_iter().chain([0.,e.yaw.rem_euclid(360.),0.]){payload.extend((x as f32).to_le_bytes());}
  self.raw_rpc(e.id,6,28456,&payload)
 }
 pub fn backpack_position(&self,e:&Entity)->io::Result<Vec<u8>>{
  if e.kind.as_ref()!="player_backpack"||e.position.iter().any(|v|!v.is_finite()){return Err(io::Error::other("invalid backpack position"));}
  let mut payload=Vec::with_capacity(12);for x in e.position{payload.extend((x as f32).to_le_bytes());}
  self.raw_rpc(e.id,self.component(e,"NetworkTransform")?,wire::stable_hash("System.Void Mirror.NetworkTransformBase::RpcTeleport(UnityEngine.Vector3)") as u16,&payload)
 }
 pub fn animal_anim(&self,e:&Entity,moving:bool)->io::Result<Vec<u8>>{let mut payload=wire::string(Some("Run")).map_err(invalid)?;payload.push(u8::from(moving));self.raw_rpc(e.id,self.component(e,"AIBrain")?,wire::stable_hash("System.Void Oxide.AI.AIBrain::RpcAnimToggleBool(System.String,System.Boolean)") as u16,&payload)}
 pub fn animal_attack_anim(&self,e:&Entity)->io::Result<Vec<u8>>{let payload=wire::string(Some("Attack")).map_err(invalid)?;self.raw_rpc(e.id,self.component(e,"AIBrain")?,wire::stable_hash("System.Void Oxide.AI.AIBrain::RpcAnimSetTrigger(System.String)") as u16,&payload)}
 pub fn animal_health(&self,e:&Entity)->io::Result<Vec<u8>>{let health=if e.animal_dead{0.}else{e.health as f32};self.raw_rpc(e.id,self.component(e,"AnimalVitals")?,wire::stable_hash("System.Void Oxide.AnimalVitals::RpcChangeHealth(System.Single)") as u16,&health.to_le_bytes())}
 pub fn animal_death(&self,e:&Entity)->io::Result<Vec<u8>>{self.raw_rpc(e.id,self.component(e,"EntityDeathHandler")?,wire::stable_hash("System.Void Oxide.EntityDeathHandler::RpcOnDeath()") as u16,&[])}
 pub fn barrel_state(&self,e:&Entity)->io::Result<Vec<Vec<u8>>>{let p=self.resources.prefabs.get(e.prefab.as_ref()).ok_or_else(||io::Error::other("barrel prefab"))?;let i=p.components.iter().position(|c|c=="LootDestroyable").ok_or_else(||io::Error::other("barrel component"))?;let mut c=0u64.to_le_bytes().to_vec();c.extend(wire::varuint(3));c.extend((e.health as f32).to_le_bytes());c.extend((e.max_health as f32).to_le_bytes());let mut state=wire::varuint(1u64<<i);state.push(c.len() as u8);state.extend(c);let mut b=wire::varuint(e.id.into());b.extend(wire::blob(Some(&state)).map_err(invalid)?);let mut out=vec![wire::message("Mirror.EntityStateMessage",&b)];if e.health<=0.{let idx=p.components.iter().position(|c|c=="EntityDeathHandler").ok_or_else(||io::Error::other("barrel death component"))?;out.push(self.raw_rpc(e.id,idx as u8,wire::stable_hash("System.Void Oxide.EntityDeathHandler::RpcOnDeath()") as u16,&[])?);}Ok(out)}
 pub fn quarry_state(&self,e:&Entity,on:bool)->io::Result<Vec<u8>>{self.sync_delta(e.id,self.component(e,"MiningQuarry")?,1,&[u8::from(on)])}
 pub fn recycler_state(&self,e:&Entity,on:bool)->io::Result<Vec<u8>>{let p=self.resources.prefabs.get(e.prefab.as_ref()).ok_or_else(||io::Error::other("recycler prefab"))?;let i=p.components.iter().position(|c|c.rsplit('.').next()==Some("Recycler")).ok_or_else(||io::Error::other("recycler component"))?;let mut c=0u64.to_le_bytes().to_vec();c.extend(wire::varuint(1));c.push(u8::from(on));let mut state=wire::varuint(1u64<<i);state.push(c.len() as u8);state.extend(c);let mut b=wire::varuint(e.id.into());b.extend(wire::blob(Some(&state)).map_err(invalid)?);Ok(wire::message("Mirror.EntityStateMessage",&b))}
 pub fn furnace_state(&self,e:&Entity,on:bool)->io::Result<Vec<u8>>{let p=self.resources.prefabs.get(e.prefab.as_ref()).ok_or_else(||io::Error::other("furnace prefab"))?;let i=p.components.iter().position(|c|c.rsplit('.').next()==Some("SmeltingStation")).ok_or_else(||io::Error::other("furnace component"))?;self.raw_rpc(e.id,i as u8,23092,&[u8::from(on)])}
 pub fn seat_state(&self,id:u32,vehicle:Option<u32>)->io::Result<Vec<u8>>{let mut c=0u64.to_le_bytes().to_vec();c.extend(wire::varuint((1<<2)|(1<<3)|(1<<7)|(1<<8)));c.extend(wire::varuint(vehicle.unwrap_or(0).into()));c.extend(wire::varuint(0));c.extend([u8::from(vehicle.is_some());2]);let mut state=wire::varuint(1<<4);state.push(c.len() as u8);state.extend(c);let mut b=wire::varuint(id.into());b.extend(wire::blob(Some(&state)).map_err(invalid)?);Ok(wire::message("Mirror.EntityStateMessage",&b))}
 pub fn seat_transition(&self,p:&Player,id:u32,enter:bool)->io::Result<SeatTransition>{
  let owner=if enter{let args=[V::U(id.into())];vec![self.rpc(p.id,"Oxide.PlayerInteraction$$RpcEnterVehicle",&args)?,self.rpc(p.id,"Oxide.PlayerInteraction$$RpcMountSeat",&args)?,crate::vehicle::owner_packet(id,true)]}else{vec![crate::vehicle::owner_packet(id,false),self.rpc(p.id,"Oxide.PlayerManager$$RpcExitVehicle",&[V::Floats(p.position.map(|x|x as f32).to_vec()),V::Floats(vec![0.;3])])?,self.force_position(p)?]};
  Ok(SeatTransition{owner,observer:vec![self.seat_state(p.id,enter.then_some(id))?]})
 }
 pub fn balance(&self,p:&Player)->io::Result<Vec<u8>>{self.rpc(p.id,"Oxide.PlayerPurchases$$TargetUpdateBalance",&[int(p.coins)])}
 pub fn initialize(&self,p:&Player)->io::Result<Vec<Vec<u8>>>{self.initialize_named(p,"Avis Survival",80)}
 pub fn initialize_named(&self,p:&Player,name:&str,capacity:u32)->io::Result<Vec<Vec<u8>>>{let mut out=vec![
  self.blueprints(p)?,
  self.rpc(p.id,"Oxide.PlayerManager$$TargetUpdateServerInfo",&[text(name),int(capacity)])?,
  self.vitals(p)?,self.balance(p)?,
  self.rpc(p.id,"Oxide.PlayerVitals$$RpcSetMetabolism",&[V::Float(20.),V::Float(0.),V::Float(0.)])?,
  self.rpc(p.id,"Oxide.PlayerVitals$$RpcSetLevelData",&[int(crate::gameplay::DEFAULT_LEVEL),V::Float(0.),int(0),int(0)])?,self.force_position(p)?];
  for slot in 0..34{out.push(self.slot(p.id,&p.slots,slot)?);}out.push(self.equipped(p)?);out.push(self.health(p)?);out.push(self.protection(p)?);Ok(out)
 }
 /// Resource RPC uses the component index of the resource prefab, not the player.
 pub fn resource_destroy(&self,e:&Entity,at:[f64;3])->io::Result<Vec<u8>>{
  let p=self.resources.prefabs.get(e.prefab.as_ref()).ok_or_else(||io::Error::other("unknown resource prefab"))?;
  let (component,key,fields)=match e.kind.as_ref(){"tree"=>("MineableTree","Oxide.MineableTree$$RpcDestroyTree",vec![V::Floats(at.map(|x|x as f32).to_vec())]),"ore"=>("MineableStone","Oxide.MineableObject$$RpcDestroyObject",vec![]),_=>return Err(io::Error::other("not a mineable resource"))};
  let index=p.components.iter().position(|c|c==component).ok_or_else(||io::Error::other("missing resource component"))?;
  let spec=self.protocol.remote_calls.get(key).ok_or_else(||io::Error::other("missing resource RPC"))?;
  let mut payload=Vec::new();for (field,v) in spec.fields.iter().zip(fields.iter()){payload.extend(wire::encode(&field[0],v).map_err(invalid)?);}
  let mut b=wire::varuint(e.id.into());b.push(u8::try_from(index).map_err(io::Error::other)?);b.extend(spec.hash.to_le_bytes());b.extend(wire::blob(Some(&payload)).map_err(invalid)?);Ok(wire::message("Mirror.RpcMessage",&b))
 }
 pub fn piece_death(&self,e:&Entity)->io::Result<Vec<u8>>{let component=self.real_piece_component(e,"EntityDeathHandler")?;self.raw_rpc(e.id,component,(wire::stable_hash("System.Void Oxide.EntityDeathHandler::RpcOnDeath()")&0xffff) as u16,&[])}
 /// The active grade must precede the destruction effect in reliable FIFO order.
 pub fn piece_destroy_packets(&self,e:&Entity)->Vec<Vec<u8>>{
  let mut packets=Vec::new();if e.kind.as_ref()=="piece"&&e.grade>0{if let Ok(grade)=self.piece_grade(e,false){packets.extend(grade);}}
  if let Ok(death)=self.piece_death(e){packets.push(death);}packets.push(remove(e.id,true));packets
 }
 pub fn piece_grade(&self,e:&Entity,sound:bool)->io::Result<Vec<Vec<u8>>>{let p=self.resources.prefabs.get(e.prefab.as_ref()).ok_or_else(||io::Error::other("piece prefab"))?;let i=piece_component(e,p).ok_or_else(||io::Error::other("piece component"))? as u8;let mut msgs=vec![self.raw_rpc(e.id,i,15022,&wire::varint(i64::from(e.grade)))?];if sound{msgs.push(self.raw_rpc(e.id,i,35224,&[])?);}Ok(msgs)}
 pub fn piece_health(&self,e:&Entity)->io::Result<Vec<u8>>{let p=self.resources.prefabs.get(e.prefab.as_ref()).ok_or_else(||io::Error::other("piece prefab"))?;let i=piece_component(e,p).ok_or_else(||io::Error::other("piece component"))?;let mut c=0u64.to_le_bytes().to_vec();c.extend(wire::varuint((1<<2)|(1<<3)|(1<<4)));c.extend(wire::varint(i64::from(e.skin)));c.extend((e.health as f32).to_le_bytes());c.extend((e.max_health as f32).to_le_bytes());let mut state=wire::varuint(1u64<<i);state.push(c.len() as u8);state.extend(c);let mut b=wire::varuint(e.id.into());b.extend(wire::blob(Some(&state)).map_err(invalid)?);Ok(wire::message("Mirror.EntityStateMessage",&b))}
 pub fn entity(&self,e:&Entity)->io::Result<Vec<u8>>{self.entity_with_lock(e,None,None)}
 pub fn entity_with_lock(&self,e:&Entity,lock:Option<(bool,bool)>,door:Option<bool>)->io::Result<Vec<u8>>{
  let p=self.resources.prefabs.get(e.prefab.as_ref()).ok_or_else(||io::Error::other("unknown resource prefab"))?;
  let mut components=BTreeMap::new();
  if (e.kind.as_ref()=="piece"&&e.grade>0)||e.skin>=0||e.prefab.as_ref()=="Resources/deployable/high_wooden_gates.prefab"||matches!(e.kind.as_ref(),"workbench"|"storage_box"|"storage_box_large"|"furnace"|"campfire"|"anvil"|"cupboard"|"sleeping_bag"){
   if let Some(i)=piece_component(e,p){let mut data=1f32.to_le_bytes().to_vec();data.extend(wire::varint(i64::from(e.grade)));data.extend(wire::varint(i64::from(e.skin)));data.extend((e.health as f32).to_le_bytes());data.extend((e.max_health as f32).to_le_bytes());components.insert(i,data);}
  }
  if e.kind.as_ref()=="cupboard"{let mut data=0f32.to_le_bytes().to_vec();data.extend([0,0,0]);components.insert(self.real_piece_component(e,"Cupboard")? as usize,data);}
  if e.kind.as_ref()=="animal"&&e.animal_dead{components.insert(self.component(e,"EntityDeathHandler")? as usize,vec![1]);}
  if e.kind.as_ref()=="barrel"{
   for (name,data) in [("EntityDeathHandler",vec![0]),("LootDestroyable",[e.health as f32,e.max_health as f32].iter().flat_map(|f|f.to_le_bytes()).collect())]{let i=p.components.iter().position(|x|x==name).ok_or_else(||io::Error::other("missing barrel component"))?;components.insert(i,data);}}
  if e.kind.as_ref()=="player_backpack"{let i=self.component(e,"NetworkName")?;components.insert(i as usize,wire::string(Some(e.display_name.as_deref().unwrap_or("Backpack"))).map_err(invalid)?);}
  if e.kind.as_ref()=="pickup"{let item=e.item.as_ref().ok_or_else(||io::Error::other("pickup missing item"))?;
   let i=p.components.iter().position(|x|x=="ItemPickup").ok_or_else(||io::Error::other("missing pickup component"))?;
   let mut data=wire::string(Some(&item.name)).map_err(invalid)?;data.extend(wire::varint(item.amount.into()));data.extend(wire::varint(item.skin.into()));components.insert(i,data);}
  if let Some((coded,locked))=lock{components.insert(self.real_piece_component(e,"Lock")? as usize,lock_fields(coded,locked));}
  if let Some(opened)=door{components.insert(self.real_piece_component(e,"Door")? as usize,vec![u8::from(opened)]);}
  let mut state=Vec::new();if !components.is_empty(){let mut mask=0u64;for &i in components.keys(){mask|=1u64.checked_shl(i as u32).ok_or_else(||io::Error::other("component index"))?;}state.extend(wire::varuint(mask));for data in components.values(){state.push(u8::try_from(data.len()).map_err(io::Error::other)?);state.extend(data);}}
  let a=e.yaw.to_radians()/2.;spawn(e.id,0,p.asset_id,e.position,e.rot.unwrap_or([0.,a.sin(),0.,a.cos()]),e.scale,&state)
 }
}
fn lock_fields(coded:bool,locked:bool)->Vec<u8>{let mut data=wire::varint(i64::from(coded));data.push(u8::from(locked));data}
fn piece_component(e:&Entity,p:&Prefab)->Option<usize>{
 let low=e.prefab.to_ascii_lowercase();
 if ["furnace","campfire","anvil","cauldron","storage_box","quarry","copter"].iter().any(|k|low.contains(k)){return Some(2);}
 if low.contains("buggy"){return Some(1);}
 if matches!(e.kind.as_ref(),"vending_machine"|"fireworks"){return p.components.iter().position(|c|c.rsplit('.').next()==Some("PieceVitals"));}
 p.components.iter().position(|c|c.rsplit('.').next()==Some("BuildingPiece")).or_else(||p.components.iter().any(|c|c=="PieceVitals").then_some(1))
}
fn spawn(id:u32,scene:u64,asset:u32,pos:[f64;3],rot:[f64;4],scale:f64,state:&[u8])->io::Result<Vec<u8>>{let mut b=wire::varuint(id.into());b.extend([0,0]);b.extend(wire::varuint(scene));b.extend(wire::varuint(asset.into()));for x in pos.into_iter().chain(rot).chain([scale;3]){if !x.is_finite(){return Err(io::Error::other("invalid transform"));}b.extend((x as f32).to_le_bytes());}b.extend(wire::blob(Some(state)).map_err(invalid)?);Ok(wire::message("Mirror.SpawnMessage",&b))}
#[derive(Deserialize)]struct LuckyItem{#[serde(rename="sceneId")]scene_id:Option<u64>,local_pos:Option<[f64;3]>,local_rot:Option<[f64;4]>,local_scale:Option<[f64;3]>}
/// Lucky wheel and terminals: scene objects, spawned by sceneId.
fn lucky_objects(dir:&Path)->Vec<Vec<u8>>{let items:Vec<LuckyItem>=match read(&dir.join("lucky_wheel_scene.json")){Ok(v)=>v,Err(_)=>return Vec::new()};items.iter().enumerate().filter_map(|(i,it)|{let sid=it.scene_id?;let p=it.local_pos?;let r=it.local_rot?;let s=it.local_scale.map(|v|v[0]).unwrap_or(1.);spawn(1000001+i as u32,sid,0,p,r,s,&[]).ok()}).collect()}
pub fn scene_object()->io::Result<Vec<u8>>{spawn(1000000,14923768562166865302,0,[0.;3],[0.,0.,0.,1.],1.,&[])}
pub fn remove(id:u32,dead:bool)->Vec<u8>{wire::message(if dead{"Mirror.ObjectDestroyMessage"}else{"Mirror.ObjectHideMessage"},&wire::varuint(id.into()))}
pub fn craft_change(id:u32,op:u8,index:u32,job:Option<&Job>)->io::Result<Vec<u8>>{if op>4||matches!(op,0..=2)!=job.is_some(){return Err(io::Error::other("craft operation"));}let mut c=1u64.to_le_bytes().to_vec();c.extend(1u32.to_le_bytes());c.push(op);if matches!(op,1..=3){c.extend(index.to_le_bytes());}if let Some(j)=job{c.extend(j.wire().map_err(invalid)?);}c.extend(wire::varuint(0));let mut state=wire::varuint(1<<7);state.push(u8::try_from(c.len()).map_err(io::Error::other)?);state.extend(c);let mut b=wire::varuint(id.into());b.extend(wire::blob(Some(&state)).map_err(invalid)?);Ok(wire::message("Mirror.EntityStateMessage",&b))}
/// Full queue replacement is bounded to five entries and only used on actual changes.
pub fn craft_sync(p:&Player)->io::Result<Vec<Vec<u8>>>{let mut out=vec![craft_change(p.id,4,0,None)?];for j in p.queue.jobs(){out.push(craft_change(p.id,0,0,Some(j))?);}Ok(out)}
/// Escape player-provided markup while preserving repeats, Unicode and punctuation.
pub fn chat_text(raw:&str)->String{{let mut out=String::new();for c in raw.trim().chars().filter(|c|!c.is_control()).map(|c|match c{'<'=>'‹','>'=>'›',c=>c}){if out.len()+c.len_utf8()>8000{break;}out.push(c);}out}}
pub fn changed_jobs(a:&std::collections::VecDeque<Job>,b:&std::collections::VecDeque<Job>)->bool{a.len()!=b.len()||a.iter().zip(b).any(|(a,b)|a.name!=b.name||a.amount!=b.amount||a.remaining!=b.remaining||a.skin!=b.skin)}

/// Centralized SOLO notice format. Never allow nested or user-controlled markup.
pub fn server_notice(raw:&str)->String{let clean=raw.trim().strip_prefix("<color=red>SERVER:</color>").unwrap_or(raw.trim()).trim();let clean=clean.strip_prefix("SERVER:").unwrap_or(clean).trim();format!("<color=red>SERVER:</color> <color=#FFFFFF>{}</color>",chat_text(clean))}
#[cfg(test)]mod notice_tests{use super::*;#[test]fn prefix_exact_and_sanitized(){assert_eq!(server_notice("SERVER: Привет"),"<color=red>SERVER:</color> <color=#FFFFFF>Привет</color>");let s=server_notice("<color=red>SERVER:</color> <size=99>x");assert_eq!(s.matches("SERVER:").count(),1);assert!(!s.contains("<size="));}}

#[cfg(test)]mod lock_spawn_regression{use super::*;use std::sync::Arc;#[test]fn door_hidden_component_and_initial_lock(){let n=NetworkWire::open(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../01_SURVIVAL_1X_7778")).unwrap();let mut e=Entity::new(Arc::from("piece"),Arc::from("Resources/construction/door_wood.prefab"),[0.;3],100.);e.id=10100;assert_eq!(n.real_piece_component(&e,"Lock").unwrap(),5);assert_eq!(n.real_piece_component(&e,"Door").unwrap(),4);let msg=n.entity_with_lock(&e,Some((true,true)),Some(false)).unwrap();let expected=[0x30,1,0,2,2,1];assert!(msg.ends_with(&expected),"{:?}",msg);let open=n.entity_with_lock(&e,Some((true,true)),Some(true)).unwrap();assert!(open.ends_with(&[0x30,1,1,2,2,1]));let gate=Entity::new(Arc::from("piece"),Arc::from("Resources/deployable/high_wooden_gates.prefab"),[0.;3],100.);assert_eq!(n.real_piece_component(&gate,"Lock").unwrap(),4);}}

#[cfg(test)]mod sleeping_bag_wire_tests{use super::*;#[test]fn arrays_match_solo_wire(){let n=NetworkWire::open(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../01_SURVIVAL_1X_7778")).unwrap();let pkt=n.sleeping_bags(7,&[(12345,[1.,2.,3.])]).unwrap();let mut expected=vec![2];expected.extend(wire::varuint(12345));expected.push(2);for x in [1f32,2.,3.]{expected.extend(x.to_le_bytes());}assert!(pkt.ends_with(&expected));assert!(n.sleeping_bags(7,&[]).unwrap().ends_with(&[1,1]));}}

#[cfg(test)]mod lootfix_wire_tests{use super::*;use std::sync::Arc;#[test]fn backpack_owner_initial_and_update(){let n=NetworkWire::open(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../01_SURVIVAL_1X_7778")).unwrap();let mut e=Entity::new(Arc::from("player_backpack"),Arc::from("Resources/objects/Backpack.prefab"),[0.;3],1.);e.id=12345;e.display_name=Some("Игрок".into());let data=wire::string(Some("Игрок")).unwrap();let mut state=vec![4,data.len() as u8];state.extend(data);assert!(n.entity(&e).unwrap().ends_with(&state));assert!(n.backpack_name(&e).unwrap().ends_with(&state));}#[test]fn fixed_level_has_no_next_level_transition(){let root=Path::new(env!("CARGO_MANIFEST_DIR")).join("..");let n=NetworkWire::open(&root.join("01_SURVIVAL_1X_7778")).unwrap();let g=crate::gameplay::Game::open(&root).unwrap();let p=g.spawn_local(1,0,0.).unwrap();let expect=n.rpc(1,"Oxide.PlayerVitals$$RpcSetLevelData",&[int(100),V::Float(0.),int(0),int(0)]).unwrap();assert!(n.initialize(&p).unwrap().contains(&expect));}}

#[cfg(test)]mod wildlife_hash_tests{use super::*;
 #[test]fn keep_original_animation_hashes(){assert_eq!(wire::stable_hash("System.Void Oxide.AI.AIBrain::RpcAnimToggleBool(System.String,System.Boolean)") as u16,44021);assert_eq!(wire::stable_hash("System.Void Oxide.AI.AIBrain::RpcAnimSetTrigger(System.String)") as u16,18698);}
}

#[cfg(test)]mod wildlife_transform_tests{use super::*;use std::sync::Arc;
 #[test]fn transform_rpc_uses_existing_id_slot_and_full_snapshot(){
  let n=NetworkWire::open(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../01_SURVIVAL_1X_7778")).unwrap();
  assert_eq!(wire::stable_hash("System.Void Mirror.NetworkTransformUnreliable::RpcServerToClientSync(Mirror.SyncData)") as u16,28456);
  let mut e=Entity::new(Arc::from("animal"),Arc::from("Resources/objects/animals/boar_ai.prefab"),[1.,2.,3.],100.);e.id=12345;e.yaw=90.;
  let msg=n.animal_transform(&e).unwrap();let mut reader=wire::Reader::new(&msg);
  assert_eq!(u16::from_le_bytes(reader.array().unwrap()),wire::message_id("Mirror.RpcMessage"));assert_eq!(reader.uint().unwrap(),12345);assert_eq!(reader.array::<1>().unwrap(),[6]);assert_eq!(u16::from_le_bytes(reader.array().unwrap()),28456);
  let payload=reader.blob().unwrap().unwrap();assert_eq!(payload.len(),25);assert_eq!(payload[0],0x77);
  for (chunk,want) in payload[1..].chunks_exact(4).zip([1f32,2.,3.,0.,90.,0.]){assert_eq!(f32::from_le_bytes(chunk.try_into().unwrap()),want);}reader.done().unwrap();
  e.position[0]=f64::NAN;assert!(n.animal_transform(&e).is_err());e.position[0]=0.;e.animal_dead=true;assert!(n.animal_transform(&e).is_err());
 }
}

#[cfg(test)]mod player_death_regression{use super::*;#[test]fn death_state_matches_python(){let root=Path::new(env!("CARGO_MANIFEST_DIR")).join("..");let w=NetworkWire::open(&root.join("01_SURVIVAL_1X_7778")).unwrap();let mut state=vec![2,10];state.extend([0;8]);state.extend([1,1]);let mut b=wire::varuint(42);b.extend(wire::blob(Some(&state)).unwrap());assert_eq!(w.player_death_state(42,true).unwrap(),wire::message("Mirror.EntityStateMessage",&b));let g=crate::gameplay::Game::open(&root).unwrap();let mut p=g.spawn_local(42,0,0.).unwrap();p.health=0.;assert_eq!(w.player_death(&p,"Test","test",1.,2).unwrap().len(),2);}}

#[cfg(test)]mod lock_indicator_tests{use super::*;use std::sync::Arc;
 #[test]fn lock_indicator_after_mount_and_relock(){let n=NetworkWire::open(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../01_SURVIVAL_1X_7778")).unwrap();let mut e=Entity::new(Arc::from("piece"),Arc::from("Resources/construction/door_wood.prefab"),[0.;3],100.);e.id=10100;for coded in [false,true]{for locked in [false,true]{for mount in [false,true]{let msgs=n.lock_state(&e,coded,locked,mount).unwrap();assert_eq!(msgs.len(),if mount{4}else{2});assert_eq!(msgs[0],n.lock_delta(&e,coded,if mount{false}else{locked}).unwrap());let raw=msgs.last().unwrap();let mut r=wire::Reader::new(raw);assert_eq!(u16::from_le_bytes(r.array::<2>().unwrap()),wire::message_id("Mirror.RpcMessage"));assert_eq!(r.uint().unwrap(),10100);assert_eq!(r.array::<1>().unwrap(),[5]);assert_eq!(u16::from_le_bytes(r.array::<2>().unwrap()),2612);assert_eq!(r.blob().unwrap().unwrap(),[u8::from(locked)]);r.done().unwrap();}}}}
}
#[cfg(test)]mod quiet_door_tests{use super::*;use std::sync::Arc;#[test]fn passive_lock_does_not_toggle_door(){let n=NetworkWire::open(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../01_SURVIVAL_1X_7778")).unwrap();let mut e=Entity::new(Arc::from("piece"),Arc::from("Resources/construction/door_wood.prefab"),[0.;3],100.);e.id=10100;for open in [false,true]{for locked in [false,true]{let msg=n.entity_with_lock(&e,Some((false,locked)),Some(open)).unwrap();assert!(msg.ends_with(&[0x30,1,u8::from(open),2,0,u8::from(locked)]));assert_eq!(n.lock_quiet(&e,false,locked,false).unwrap(),vec![n.lock_delta(&e,false,locked).unwrap()]);assert_eq!(n.lock_quiet(&e,false,locked,true).unwrap().len(),3);}}}}

#[cfg(test)]mod python_lock_visual_regression{use super::*;use std::sync::Arc;#[test]fn actual_state_and_original_visual_hashes(){let n=NetworkWire::open(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../01_SURVIVAL_1X_7778")).unwrap();let mut e=Entity::new(Arc::from("piece"),Arc::from("Resources/construction/door_wood.prefab"),[0.;3],100.);e.id=10100;for locked in [false,true]{let msgs=n.python_lock_visual(&e,true,locked,true).unwrap();assert_eq!(msgs.len(),8);assert_eq!(msgs.first(),msgs.last());for (msg,hash) in msgs[4..7].iter().zip([2612u16,43513,42501]){let mut r=wire::Reader::new(msg);r.array::<2>().unwrap();assert_eq!(r.uint().unwrap(),10100);assert_eq!(r.array::<1>().unwrap(),[5]);assert_eq!(r.array::<2>().unwrap(),hash.to_le_bytes());assert_eq!(r.blob().unwrap().unwrap(),[u8::from(locked)]);}}}}

#[cfg(test)]mod destruction_grade_regression{use super::*;use std::sync::Arc;
 #[test]fn stone_and_metal_grade_precedes_death_and_destroy(){let w=NetworkWire::open(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../01_SURVIVAL_1X_7778")).unwrap();let mut e=Entity::new(Arc::from("piece"),Arc::from("Resources/construction/wall_wood.prefab"),[0.;3],200.);e.id=10000;for grade in [1,2]{e.grade=grade;let packets=w.piece_destroy_packets(&e);assert_eq!(packets.len(),3);assert_eq!(packets[0],w.piece_grade(&e,false).unwrap()[0]);assert_eq!(packets[1],w.piece_death(&e).unwrap());assert_eq!(packets[2],remove(e.id,true));assert!(w.entity(&e).unwrap().len()>w.entity(&{let mut wood=e.clone();wood.grade=0;wood}).unwrap().len());}}
}

#[cfg(test)]mod physics_rpc_tests{use super::*;use std::sync::Arc;
 #[test]fn death_force_is_zero_not_world_position(){let root=Path::new(env!("CARGO_MANIFEST_DIR")).join("..");let w=NetworkWire::open(&root.join("01_SURVIVAL_1X_7778")).unwrap();let g=crate::gameplay::Game::open(&root).unwrap();let mut p=g.spawn_local(1,0,0.).unwrap();p.position=[900.,45.,-700.];let msgs=w.player_death(&p,"Test","test",1.,0).unwrap();let mut r=wire::Reader::new(&msgs[1]);r.array::<2>().unwrap();assert_eq!(r.uint().unwrap(),1);r.array::<1>().unwrap();assert_eq!(u16::from_le_bytes(r.array().unwrap()),59844);let data=r.blob().unwrap().unwrap();assert_eq!(&data[data.len()-24..data.len()-12],&[0;12]);let expected:Vec<_>=p.position.into_iter().flat_map(|v|(v as f32).to_le_bytes()).collect();assert_eq!(&data[data.len()-12..],expected.as_slice());}
 #[test]fn backpack_correction_uses_original_component_and_id(){let root=Path::new(env!("CARGO_MANIFEST_DIR")).join("..");let w=NetworkWire::open(&root.join("01_SURVIVAL_1X_7778")).unwrap();let mut e=Entity::new(Arc::from("player_backpack"),Arc::from("Resources/objects/Backpack.prefab"),[3.,5.,7.],1.);e.id=10042;let msg=w.backpack_position(&e).unwrap();let mut r=wire::Reader::new(&msg);assert_eq!(u16::from_le_bytes(r.array().unwrap()),wire::message_id("Mirror.RpcMessage"));assert_eq!(r.uint().unwrap(),10042);assert_eq!(r.array::<1>().unwrap(),[1]);assert_eq!(u16::from_le_bytes(r.array().unwrap()),8800);let d=r.blob().unwrap().unwrap();let mut v=wire::Reader::new(d);assert_eq!([v.f32().unwrap(),v.f32().unwrap(),v.f32().unwrap()],[3.,5.,7.]);v.done().unwrap();}
}
