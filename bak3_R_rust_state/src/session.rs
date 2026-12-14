//! Offline session state and exact incoming command decoder for the SOLO client.
//! No socket listener is opened. Authentication does not grant gameplay before Ready.
use crate::{playfab::{PlayFab,VerifiedAccount},settings::Settings};
use revoked_core::wire::{self,Reader};
use std::{io,path::Path};
fn bad()->io::Error{io::Error::new(io::ErrorKind::InvalidData,"invalid client message")}
fn wire_err(_:wire::Error)->io::Error{bad()}
pub const VERSION:i64=369744028;
pub const VERSION_NOTICE:&str="Обновите версию игры";
pub fn version_gate(version:i64)->Option<&'static str>{(version!=VERSION).then_some(VERSION_NOTICE)}
pub struct Login {pub claimed:String,ticket:String,pub version:i64}
#[derive(Debug,Clone,PartialEq)]pub struct Move {pub state:u8,pub position:[f64;3],pub direction:[f64;3],pub velocity:[f64;3],pub yaw:f64}
#[derive(Debug,Clone,PartialEq)]pub enum Action{Ready,Move(Move),Harvest(u32),Craft(String,u32,i32),Cancel(usize),Equip(i8),Chat(String),Drag(u8,u8),Split(u8,u32),Blueprints,Research(String),Drop(u8),ExternalDrop(String,u8),Pickup(u32),Look(f32),Aim(bool),Console(String),Consume(u8),StopLoot,InteractComponent(u32,i64),SwitchRecycler(u32,bool),SwitchFire(u32,bool),RepairStation(u32),Keylock(u32),EnterLockCode(String),ExternalDrag(String,u8,String,u8),TeamCreate(String),TeamInvite(String),TeamAnswer(bool),TeamKick(String),TeamLeave,ClientInfo(i64,String),ClearCupboard(u32),ShopAdd(u32,String,u32,String,u32),ShopRemove(u32,u32),ShopBuy(u32,u32,u32),Landed(f32),ResetCharacter,Respawn(Option<u32>),StoreBuy(String,u32),Reload(i64,bool),FireAnim,ExitSeat,GameToolHit(i64,bool,u32,i64,i64),GameShot(i64,bool,u32,i64),SpearLaunch(i64,[f64;3],[f64;3]),IgnoredClientFx,Build(crate::building::Placement),BuildShort(u16,u32)}
#[derive(Debug,Clone,PartialEq)]pub struct Command{pub owner:u32,pub action:Action}
pub fn login(raw:&[u8])->io::Result<Login>{
 let mut r=Reader::new(raw);if u16::from_le_bytes(r.array::<2>().map_err(wire_err)?)!=wire::message_id("LoginMsg"){return Err(bad());}
 let claimed=r.string().map_err(wire_err)?.unwrap_or_default();let ticket=r.string().map_err(wire_err)?.ok_or_else(bad)?;let version=r.integer().map_err(wire_err)?;r.done().map_err(wire_err)?;
 if claimed.len()>128||ticket.is_empty()||ticket.len()>8192{return Err(bad());}Ok(Login{claimed,ticket,version})
}
// Do not log tickets or accept the claimed ID in place of PlayFab authentication.
pub fn verified_login(request:&Login,pf:&PlayFab)->io::Result<VerifiedAccount>{
 pf.authenticate(&request.ticket).map_err(|_|io::Error::new(io::ErrorKind::PermissionDenied,"PlayFab authentication failed"))
}
pub fn authenticate(request:&Login,pf:&PlayFab,settings:&Settings,db:&Path,unix_now:f64)->io::Result<VerifiedAccount>{
 if !unix_now.is_finite(){return Err(bad());}
 if version_gate(request.version).is_some(){return Err(io::Error::new(io::ErrorKind::PermissionDenied,VERSION_NOTICE));}
 let identity=verified_login(request,pf)?;
 if !settings.public(){let mut db=revoked_access::open(db).map_err(|_|io::Error::other("access database unavailable"))?;
 let result=revoked_access::status(&mut db,identity.id(),unix_now).map_err(|_|io::Error::other("access check failed"))?;
 if !matches!(result,revoked_access::State::Active(_)){return Err(io::Error::new(io::ErrorKind::PermissionDenied,"active pass required"));}}
 Ok(identity)
}
pub fn scene_messages(scene:&str)->io::Result<[Vec<u8>;2]>{let mut b=wire::string(Some(scene)).map_err(wire_err)?;b.extend([0,0]);Ok([wire::message("LoginSuccessMsg",&[]),wire::message("Mirror.SceneMessage",&b)])}
pub fn is_ready(raw:&[u8])->bool{raw==wire::message_id("Mirror.ReadyMessage").to_le_bytes().as_slice()||raw==wire::message_id("Mirror.AddPlayerMessage").to_le_bytes().as_slice()}
fn slot_parts(p:&mut Reader<'_>)->io::Result<(String,u8)>{let c=p.string().map_err(wire_err)?.ok_or_else(bad)?.to_ascii_lowercase().replace([' ','_'],"");let i=u8::try_from(p.integer().map_err(wire_err)?).map_err(|_|bad())?;if c.len()>40||i>33{return Err(bad());}Ok((c,i))}
pub fn personal_index(c:&str,i:u8)->Option<u8>{match c{"inventory" if i<24=>Some(i),"hotbar" if i<6=>Some(24+i),"hotbar" if (24..30).contains(&i)=>Some(i),"headequipment" if i==0||i==30=>Some(30),"torsoequipment" if i==0||i==31=>Some(31),"legsequipment" if i==0||i==32=>Some(32),"feetequipment" if i==0||i==33=>Some(33),"equipment"|"armor" if i<4=>Some(30+i),"equipment"|"armor" if (30..34).contains(&i)=>Some(i),_=>None}}
fn personal_slot(p:&mut Reader<'_>)->io::Result<u8>{let(c,i)=slot_parts(p)?;personal_index(&c,i).ok_or_else(bad)}
fn bool_value(p:&mut Reader<'_>)->io::Result<bool>{match p.array::<1>().map_err(wire_err)?[0]{0=>Ok(false),1=>Ok(true),_=>Err(bad())}}
fn short_string(p:&mut Reader<'_>)->io::Result<String>{let x=p.string().map_err(wire_err)?.ok_or_else(bad)?;if x.len()>128{return Err(bad());}Ok(x)}
fn target(p:&mut Reader<'_>)->io::Result<u32>{u32::try_from(p.uint().map_err(wire_err)?).map_err(|_|bad())}

fn positive(p:&mut Reader<'_>)->io::Result<u32>{u32::try_from(p.integer().map_err(wire_err)?).ok().filter(|n|*n>0&&*n<=1_000_000).ok_or_else(bad)}
pub fn command_owner(raw:&[u8])->Option<u32>{let mut r=Reader::new(raw);if u16::from_le_bytes(r.array::<2>().ok()?)!=wire::message_id("Mirror.CommandMessage"){return None;}u32::try_from(r.uint().ok()?).ok()}
pub fn command(raw:&[u8],expected:u32)->io::Result<Command>{
 let mut r=Reader::new(raw);if u16::from_le_bytes(r.array::<2>().map_err(wire_err)?)!=wire::message_id("Mirror.CommandMessage"){return Err(bad());}
 let owner=u32::try_from(r.uint().map_err(wire_err)?).map_err(|_|bad())?;if expected==0||owner!=expected{return Err(io::Error::new(io::ErrorKind::PermissionDenied,"command ownership"));}
 let component=r.array::<1>().map_err(wire_err)?[0];let function=u16::from_le_bytes(r.array::<2>().map_err(wire_err)?);let payload=r.blob().map_err(wire_err)?.unwrap_or_default();r.done().map_err(wire_err)?;if payload.len()>8192{return Err(bad());}
 if component==10&&payload.len()>4{return Ok(Command{owner,action:Action::Build(crate::building::decode(payload)?)});}
 let mut p=Reader::new(payload);let action=match (component,function){
 (10,29351|29902|29496)=>Action::BuildShort(function,target(&mut p)?),
 (4,22000)=>Action::Ready,
 (4,19256|56962)=>Action::ExitSeat,
 (12,26688)=>{let item=p.integer().map_err(wire_err)?;let mut v=[0.;6];for n in &mut v{*n=f64::from(p.f32().map_err(wire_err)?);}let _=p.integer().map_err(wire_err)?;Action::SpearLaunch(item,[v[0],v[1],v[2]],[v[3],v[4],v[5]])},
 (12,48565)=>{let _=p.integer().map_err(wire_err)?;for _ in 0..7{let n=p.f32().map_err(wire_err)?;if !n.is_finite(){return Err(bad());}}let _=p.integer().map_err(wire_err)?;Action::IgnoredClientFx},
 (12,61509)=>{let weapon=p.integer().map_err(wire_err)?;let hit=bool_value(&mut p)?;let id=target(&mut p)?;let hitbox=p.integer().map_err(wire_err)?;for _ in 0..6{let v=p.f32().map_err(wire_err)?;if !v.is_finite()||v.abs()>=1e6{return Err(bad());}}let _=p.integer().map_err(wire_err)?;Action::GameShot(weapon,hit,id,hitbox)},
 (12,45826)=>Action::GameToolHit(p.integer().map_err(wire_err)?,bool_value(&mut p)?,target(&mut p)?,p.integer().map_err(wire_err)?,p.integer().map_err(wire_err)?),
 (4,3072)=>Action::ResetCharacter,
 (4,18544)=>Action::Respawn(None),
 (4,20897)=>Action::Respawn(Some(target(&mut p)?)),
 (5,59084)=>{let n=p.f32().map_err(wire_err)?;if !n.is_finite()||n.abs()>1000.{return Err(bad());}Action::Landed(n)},
 (15,38725)=>Action::StoreBuy(short_string(&mut p)?,positive(&mut p)?),
 (12,41530)=>Action::Reload(p.integer().map_err(wire_err)?,bool_value(&mut p)?),
 (12,17325)=>Action::FireAnim,
 (4,42609)=>{let category=p.integer().map_err(wire_err)?;let info=p.string().map_err(wire_err)?.ok_or_else(bad)?;if info.len()>2048{return Err(bad());}Action::ClientInfo(category,info)},
 (9,42845)=>Action::ClearCupboard(target(&mut p)?),
 (9,42842)=>Action::ShopAdd(target(&mut p)?,short_string(&mut p)?,positive(&mut p)?,short_string(&mut p)?,positive(&mut p)?),
 (9,19406)=>Action::ShopRemove(target(&mut p)?,positive(&mut p)?),
 (9,44580)=>Action::ShopBuy(target(&mut p)?,positive(&mut p)?,positive(&mut p)?),
 (4,1021)=>{let a=p.f32().map_err(wire_err)?;if !a.is_finite()||a.abs()>360.{return Err(bad());}Action::Look(a)},
 (4,17347)=>{let t=p.string().map_err(wire_err)?.ok_or_else(bad)?;if t.len()>1024{return Err(bad());}Action::Console(t)},
 (12,48268)=>{let v=p.array::<1>().map_err(wire_err)?[0];if v>1{return Err(bad());}Action::Aim(v==1)},
 (4,33767)=>{let t=p.string().map_err(wire_err)?.ok_or_else(bad)?;Action::Chat(t)},
 (2,46153)=>{let state=p.array::<1>().map_err(wire_err)?[0];if state>7{return Err(bad());}let mut a=[0.;10];for x in &mut a{*x=f64::from(p.f32().map_err(wire_err)?);if x.abs()>=1e6{return Err(bad());}}Action::Move(Move{state,position:[a[0],a[1],a[2]],direction:[a[3],a[4],a[5]],velocity:[a[6],a[7],a[8]],yaw:a[9]})},
 (6,60668)=>{let(c,i)=slot_parts(&mut p)?;match personal_index(&c,i){Some(n)=>Action::Drop(n),None=>Action::ExternalDrop(c,i)}},
 (9,41969)=>Action::Pickup(u32::try_from(p.uint().map_err(wire_err)?).map_err(|_|bad())?),
 (9,42442)=>Action::Harvest(u32::try_from(p.uint().map_err(wire_err)?).map_err(|_|bad())?),
 (7,23221)=>{let name=p.string().map_err(wire_err)?.ok_or_else(bad)?;let amount=u32::try_from(p.integer().map_err(wire_err)?).map_err(|_|bad())?;let skin=i32::try_from(p.integer().map_err(wire_err)?).map_err(|_|bad())?;if name.is_empty()||name.len()>128||!(1..=1000).contains(&amount)||!(-1..1_000_000).contains(&skin){return Err(bad());}Action::Craft(name,amount,skin)},
 (13,25815)=>Action::Blueprints,
 (13,609)=>{let n=p.string().map_err(wire_err)?.ok_or_else(bad)?;if n.is_empty()||n.len()>128{return Err(bad());}Action::Research(n)},
 (7,52510)=>Action::Cancel(usize::try_from(p.integer().map_err(wire_err)?).map_err(|_|bad())?),
 (6,4694)=>{let (a,i)=slot_parts(&mut p)?;let(b,j)=slot_parts(&mut p)?;match(personal_index(&a,i),personal_index(&b,j)){(Some(x),Some(y))=>Action::Drag(x,y),_=>Action::ExternalDrag(a,i,b,j)}},
 (6,48155)=>Action::Consume(personal_slot(&mut p)?),
 (8,7343)=>Action::StopLoot,
 (9,21735)=>Action::InteractComponent(target(&mut p)?,p.integer().map_err(wire_err)?),
 (9,9307)=>Action::SwitchRecycler(target(&mut p)?,bool_value(&mut p)?),
 (9,63394)=>Action::SwitchFire(target(&mut p)?,bool_value(&mut p)?),
 (9,5198|8647)=>Action::RepairStation(target(&mut p)?),
 (9,26607)=>Action::Keylock(target(&mut p)?),
 (9,45811)=>Action::EnterLockCode(short_string(&mut p)?),
 (17,3101)=>Action::TeamCreate(short_string(&mut p)?),
 (17,27338)=>Action::TeamInvite(short_string(&mut p)?),
 (17,7324)=>Action::TeamAnswer(bool_value(&mut p)?),
 (17,35232)=>Action::TeamKick(short_string(&mut p)?),
 (17,33004)=>Action::TeamLeave,
 (6,13928)=>{let slot=personal_slot(&mut p)?;let n=u32::try_from(p.integer().map_err(wire_err)?).map_err(|_|bad())?;Action::Split(slot,n)},
 (6,62753)=>{let n=i8::try_from(p.integer().map_err(wire_err)?).map_err(|_|bad())?;if !(-1..6).contains(&n){return Err(bad());}Action::Equip(n)},
 _=>return Err(io::Error::new(io::ErrorKind::Unsupported,"command not migrated"))};p.done().map_err(wire_err)?;Ok(Command{owner,action})
}
#[cfg(test)]mod tests{use super::*;
 fn msg(owner:u32,c:u8,h:u16,p:&[u8])->Vec<u8>{let mut b=wire::varuint(owner.into());b.push(c);b.extend(h.to_le_bytes());b.extend(wire::blob(Some(p)).unwrap());wire::message("Mirror.CommandMessage",&b)}
 #[test]fn character_reset_and_respawn_commands(){assert_eq!(command(&msg(1,4,3072,&[]),1).unwrap().action,Action::ResetCharacter);assert_eq!(command(&msg(1,4,18544,&[]),1).unwrap().action,Action::Respawn(None));assert_eq!(command(&msg(1,4,20897,&wire::varuint(12345)),1).unwrap().action,Action::Respawn(Some(12345)));assert!(command(&msg(1,4,3072,&[1]),1).is_err());}
 #[test]fn external_drop_decodes(){let mut b=wire::string(Some("Player Loot")).unwrap();b.extend(wire::varint(33));assert_eq!(command(&msg(1,6,60668,&b),1).unwrap().action,Action::ExternalDrop("playerloot".into(),33));}
 #[test]fn command_checks(){let mut b=wire::string(Some("plank")).unwrap();b.extend(wire::varint(2));b.extend(wire::varint(-1));let m=msg(1,7,23221,&b);assert_eq!(command(&m,1).unwrap().action,Action::Craft("plank".into(),2,-1));assert!(command(&m,2).is_err());assert!(command(&msg(1,9,42442,&[1,2]),1).is_err());assert!(command(&msg(1,0,0,&[]),1).is_err());}
 #[test]fn login_version(){let mut b=wire::string(Some("CLAIMED")).unwrap();b.extend(wire::string(Some("not-a-real-ticket")).unwrap());b.extend(wire::varint(VERSION));let r=login(&wire::message("LoginMsg",&b)).unwrap();assert_eq!(r.version,VERSION);assert_eq!(r.claimed,"CLAIMED");assert!(login(&wire::message("LoginMsg",&b[..b.len()-1])).is_err());}
 #[test]fn movement_decode(){let mut b=vec![2];for n in 0..10{b.extend((n as f32).to_le_bytes());}let a=command(&msg(1,2,46153,&b),1).unwrap().action;match a{Action::Move(m)=>assert_eq!(m.velocity,[6.,7.,8.]),_=>panic!()};b[0]=8;assert!(command(&msg(1,2,46153,&b),1).is_err());}
}

/// Preserve reliable command order; only transport ping is independent.
pub fn prioritize_frame(messages:&mut [&[u8]],owner:u32){
 let ping=wire::message_id("Mirror.NetworkPingMessage").to_le_bytes();let plain=owner!=0&&!messages.iter().any(|raw|is_ready(raw)||matches!(command(raw,owner).map(|c|c.action),Ok(Action::Ready|Action::Respawn(_)|Action::ResetCharacter|Action::Console(_)))||matches!(command(raw,owner).map(|c|c.action),Ok(Action::Chat(t)) if t.trim_start().starts_with('/')));
 messages.sort_by_cached_key(|raw|if raw.starts_with(&ping){0}else if plain&&matches!(command(raw,owner).map(|c|c.action),Ok(Action::Chat(_))){1}else{2});
}
#[cfg(test)] mod chat_priority_tests {use super::*;#[test]fn preserve_chat_and_command_order(){fn msg(text:&str)->Vec<u8>{let mut b=wire::varuint(1);b.push(4);b.extend(33767u16.to_le_bytes());b.extend(wire::blob(Some(&wire::string(Some(text)).unwrap())).unwrap());wire::message("Mirror.CommandMessage",&b)}let a=msg("/item");let b=msg("hello");let c=msg("/save");let ping=wire::message("Mirror.NetworkPingMessage",&[]);let mut v=vec![a.as_slice(),b.as_slice(),c.as_slice(),ping.as_slice()];prioritize_frame(&mut v,1);assert_eq!(v,vec![ping.as_slice(),a.as_slice(),b.as_slice(),c.as_slice()]);let long="Привет".repeat(300);assert_eq!(command(&msg(&long),1).unwrap().action,Action::Chat(long));}}

#[cfg(test)]mod launch_tests{use super::*;#[test]fn decodes_original_launch(){let mut b=wire::varint(55);for n in [1_f32,2.,3.,4.,5.,6.]{b.extend(n.to_le_bytes());}b.extend(wire::varint(1));let mut body=wire::varuint(1);body.push(12);body.extend(26688u16.to_le_bytes());body.extend(wire::blob(Some(&b)).unwrap());let msg=wire::message("Mirror.CommandMessage",&body);assert_eq!(command(&msg,1).unwrap().action,Action::SpearLaunch(55,[1.,2.,3.],[4.,5.,6.]));}}

#[cfg(test)] mod version_gate_tests { use super::*; #[test] fn wrong_version_parses_but_is_gated(){ for v in [369744028,1337,8876,8878,0,-1,8877] {let mut b=wire::string(Some("CLAIMED")).unwrap();b.extend(wire::string(Some("test-ticket")).unwrap());b.extend(wire::varint(v));let login=login(&wire::message("LoginMsg",&b)).unwrap();assert_eq!(login.version,v);assert_eq!(version_gate(v).is_none(),v==8877);}} }
