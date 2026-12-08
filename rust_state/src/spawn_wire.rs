//! Candidate Mirror SpawnMessage for a player, ported from SOLO sess_1.py.
//! No scene-object replication or initialization RPCs are sent by this module.
use crate::gameplay::Player;
use revoked_core::wire::{self,Error,Result};
use serde::Deserialize;
use std::{collections::BTreeMap,path::Path};
#[derive(Deserialize)]pub struct Visuals{equipment_pieces:Vec<String>,fp_object_ids:BTreeMap<String,i64>}
impl Visuals{pub fn open(p:&Path)->std::io::Result<Self>{serde_json::from_reader(std::io::BufReader::new(std::fs::File::open(p)?)).map_err(std::io::Error::other)}}
pub fn spawn_message(p:&Player,account:&str,name:&str,local:bool,visuals:&Visuals)->Result<Vec<u8>>{
 if p.id==0||p.id>=10000||account.is_empty()||account.len()>128||name.len()>128||!p.position.iter().all(|x|x.is_finite()&&x.abs()<1e6){return Err(Error::Invalid);}
 let mut manager=wire::string(Some(account))?;manager.extend(wire::string(Some(""))?);manager.extend([0,0,0,0]);manager.extend(0f32.to_le_bytes());manager.extend([0,0,0]);manager.extend(wire::string(Some(name))?);
 let mut worn=BTreeMap::new();for i in 30..34{if let Some(it)=p.slots.get(&i){if visuals.equipment_pieces.contains(&it.name)&&it.name!="body"&&it.name!="default.skirt"{worn.entry(it.name.as_str()).or_insert(it.skin);}}}
 let legs=worn.keys().any(|n|n.contains("leggings"));let mut eq=(visuals.equipment_pieces.len() as u32).to_le_bytes().to_vec();for name in &visuals.equipment_pieces{let (visible,skin)=if name=="body"{(true,0)}else if name=="default.skirt"{(!legs,0)}else if let Some(&s)=worn.get(name.as_str()){(true,s.max(0))}else{(false,-1)};eq.push(u8::from(visible));eq.extend(wire::varint(i64::from(skin)));}eq.extend(0u32.to_le_bytes());
 let weapon=if p.selected>=0{p.slots.get(&(24+p.selected as u8)).and_then(|i|visuals.fp_object_ids.get(&i.name)).copied().unwrap_or(-1)}else{-1};let mut weapon_state=wire::varint(weapon);weapon_state.push(1);
 let mut state=wire::varuint((1<<1)|(1<<4)|(1<<7)|(1<<11)|(1<<12));let crafter=p.queue.initial()?;for part in [vec![u8::from(p.health<=0.)],manager,crafter,eq,weapon_state]{let len=u8::try_from(part.len()).map_err(|_|Error::TooLong)?;state.push(len);state.extend(part);}
 let mut payload=wire::varuint(u64::from(p.id));payload.extend([u8::from(local),u8::from(local)]);payload.extend(wire::varuint(0));payload.extend(wire::varuint(3642189694));let half=(crate::gameplay::Game::yaw(p).to_radians()*0.5) as f32;let rotation=if local{[0.,0.,0.,1.,1.,1.,1.]}else{[0.,half.sin(),0.,half.cos(),1.,1.,1.]};for v in p.position.map(|x|x as f32).into_iter().chain(rotation){payload.extend(v.to_le_bytes());}payload.extend(wire::blob(Some(&state))?);Ok(wire::message("Mirror.SpawnMessage",&payload))
}
/// PlayerWeapon SyncVar delta from SOLO sess_3.equip_visual. Only the selected
/// item is sent; no new player SpawnMessage and no CmdEquipItem echo.
pub fn weapon_delta(p:&Player,visuals:&Visuals)->Result<Vec<u8>>{
 let weapon=if p.selected>=0{p.slots.get(&(24+p.selected as u8)).and_then(|i|visuals.fp_object_ids.get(&i.name)).copied().unwrap_or(-1)}else{-1};
 let mut c=0u64.to_le_bytes().to_vec();c.extend(wire::varuint(3));c.extend(wire::varint(weapon));c.push(1);let mut state=wire::varuint(1<<12);state.push(u8::try_from(c.len()).map_err(|_|Error::TooLong)?);state.extend(c);let mut b=wire::varuint(p.id.into());b.extend(wire::blob(Some(&state))?);Ok(wire::message("Mirror.EntityStateMessage",&b))
}

/// Mirror native SyncList OP_SET: synchronize equipment without destroying the player.
pub fn armor_delta(id:u32,old:&revoked_core::crafting::Slots,new:&revoked_core::crafting::Slots,v:&Visuals)->Result<Option<Vec<u8>>>{
 fn state(slots:&revoked_core::crafting::Slots,name:&str)->(bool,i32){if name=="body"{return (true,0);}if name=="default.skirt"{return (!(30..34).filter_map(|i|slots.get(&i)).any(|i|i.name.contains("leggings")),0);} (30..34).filter_map(|i|slots.get(&i)).find(|it|it.name==name).map(|it|(true,it.skin.max(0))).unwrap_or((false,-1))}
 let changed:Vec<_>=v.equipment_pieces.iter().enumerate().filter_map(|(i,n)|{let x=state(new,n);(state(old,n)!=x).then_some((i,x))}).collect();if changed.is_empty(){return Ok(None);}let mut c=1u64.to_le_bytes().to_vec();c.extend((changed.len() as u32).to_le_bytes());for (i,(show,skin)) in changed{c.push(1);c.extend((i as u32).to_le_bytes());c.push(u8::from(show));c.extend(wire::varint(skin.into()));}let mut state=wire::varuint(1<<11);state.push(u8::try_from(c.len()).map_err(|_|Error::TooLong)?);state.extend(c);let mut b=wire::varuint(id.into());b.extend(wire::blob(Some(&state))?);Ok(Some(wire::message("Mirror.EntityStateMessage",&b)))
}
