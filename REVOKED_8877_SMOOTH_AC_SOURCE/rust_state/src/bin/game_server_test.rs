//! Isolated network integration harness. External TCP testing is opt-in. Never publishes
//! production server status (optional separate test heartbeat), or modifies production files. Local roles only. Real verified
//! PlayFab account AND explicit local test allowlist are required.
use revoked_state::{gameplay::{Game,Outcome,Player},network_wire::{self,NetworkWire},playfab::{PlayFab,VerifiedAccount},replicas::{Change,Replicas},session::{self,Action,Command},settings::Settings,spawn_wire::{self,Visuals},store,test_saves::TestSaves};
use revoked_core::{transport,wire};
use revoked_state::{moderation::{self,Moderation,Punishment},game_clock::GameClock,dev_roles::{self,Role,Roles}};
use std::{collections::{BTreeMap,BTreeSet},io::{self,Read,Write},net::{Shutdown,TcpListener,TcpStream},path::PathBuf,sync::{Arc,mpsc::{self,SyncSender},atomic::{AtomicBool,AtomicUsize,Ordering}},thread,time::{Duration,Instant,SystemTime,UNIX_EPOCH}};
const MAX_CLIENTS:usize=80;
static CHAT_SEQ:AtomicUsize=AtomicUsize::new(1);
fn chat_fingerprint(raw:&[u8])->u64{use std::hash::{Hash,Hasher};let mut h=std::collections::hash_map::DefaultHasher::new();raw.hash(&mut h);h.finish()}
fn chat_command_meta(raw:&[u8])->Option<(u32,u16)>{let mut r=wire::Reader::new(raw);if u16::from_le_bytes(r.array::<2>().ok()?)!=wire::message_id("Mirror.CommandMessage"){return None;}let id=u32::try_from(r.uint().ok()?).ok()?;let c=r.array::<1>().ok()?[0];let hash=u16::from_le_bytes(r.array::<2>().ok()?);(c==4&&matches!(hash,33767|17347)).then_some((id,hash))}
static STOP:AtomicBool=AtomicBool::new(false);
extern "C" fn stop_signal(_:libc::c_int){STOP.store(true,Ordering::Relaxed);}
fn stopping()->bool{STOP.load(Ordering::Relaxed)}
fn error(s:&str)->io::Error{io::Error::other(s)}
fn unix()->io::Result<f64>{Ok(SystemTime::now().duration_since(UNIX_EPOCH).map_err(io::Error::other)?.as_secs_f64())}
fn werr(_:wire::Error)->io::Error{error("invalid wire message")}
const OUT_QUEUE:usize=512;
const OPTIONAL_BACKLOG:usize=2;
const MAX_PENDING_BYTES:usize=4*1024*1024;
const OPTIONAL_PENDING_BYTES:usize=64*1024;
struct OutBatch{frames:Vec<Vec<u8>>,bytes:usize}
fn reserve_bytes(counter:&AtomicUsize,bytes:usize,limit:usize)->bool{counter.fetch_update(Ordering::AcqRel,Ordering::Acquire,|n|n.checked_add(bytes).filter(|v|*v<=limit)).is_ok()}
const REPLICA_BACKLOG:usize=8;
fn relay_near(a:[f64;3],b:[f64;3])->bool{(a[0]-b[0]).powi(2)+(a[2]-b[2]).powi(2)<=150.0f64.powi(2)}
fn player_scope(id:u32,pos:[f64;3],eligible:&[(u32,[f64;3])],known:&BTreeSet<u32>)->BTreeSet<u32>{eligible.iter().filter(|(n,q)|*n!=id&&relay_near(pos,*q)&&(known.contains(n)||wildlife_distance2(pos,*q)<=145.0f64.powi(2))).map(|(n,_)|*n).collect()}
const WILDLIFE_SEND_INTERVAL:f64=0.034;/*WILD2*/
const WILDLIFE_PEER_LIMIT:usize=48;/*WILD1*/
fn wildlife_distance2(a:[f64;3],b:[f64;3])->f64{(a[0]-b[0]).powi(2)+(a[2]-b[2]).powi(2)}
#[derive(Clone)]struct Out{tx:SyncSender<OutBatch>,priority:Option<SyncSender<Vec<u8>>>,chat_tx:Option<mpsc::Sender<Vec<u8>>>,chat_bytes:Arc<AtomicUsize>,chat_owner:Arc<AtomicUsize>,socket:Arc<TcpStream>,pending:Arc<AtomicUsize>,bytes:Arc<AtomicUsize>,skipped:Arc<AtomicUsize>}
impl Out{
 fn enqueue(&self,frames:Vec<Vec<u8>>,optional:bool,now:f64)->io::Result<()> {
  if frames.is_empty(){return Ok(());}
  let bytes:usize=frames.iter().map(Vec::len).sum();
  let limit=if optional{OPTIONAL_PENDING_BYTES}else{MAX_PENDING_BYTES};
  if optional{if self.pending.fetch_update(Ordering::AcqRel,Ordering::Acquire,|n|(n<OPTIONAL_BACKLOG).then_some(n+1)).is_err(){self.skipped.fetch_add(1,Ordering::Relaxed);return Ok(());}}else{self.pending.fetch_add(1,Ordering::AcqRel);}
  if !reserve_bytes(&self.bytes,bytes,limit){self.pending.fetch_sub(1,Ordering::AcqRel);if optional{self.skipped.fetch_add(1,Ordering::Relaxed);return Ok(());}eprintln!("NET disconnect: reliable byte limit; queued={}; batch={bytes}; uptime={now:.1}",self.bytes.load(Ordering::Relaxed));self.close();return Err(error("outbound byte limit"));}
  if let Err(e)=self.tx.try_send(OutBatch{frames,bytes}){self.pending.fetch_sub(1,Ordering::AcqRel);self.bytes.fetch_sub(bytes,Ordering::AcqRel);if optional{self.skipped.fetch_add(1,Ordering::Relaxed);return Ok(());}eprintln!("NET disconnect: reliable queue {}; uptime={now:.1}",match e{mpsc::TrySendError::Full(_)=>"full",mpsc::TrySendError::Disconnected(_)=>"closed"});self.close();return Err(error("outbound queue unavailable"));}Ok(())
 }
 fn send(&self,msgs:Vec<Vec<u8>>,now:f64)->io::Result<()>{if msgs.is_empty(){return Ok(());}let refs:Vec<_>=msgs.iter().map(Vec::as_slice).collect();self.enqueue(transport::frames(&refs,now)?,false,now)}
 fn send_optional(&self,msgs:Vec<Vec<u8>>,now:f64){if msgs.is_empty(){return;}if self.pending.load(Ordering::Acquire)>=OPTIONAL_BACKLOG||self.bytes.load(Ordering::Acquire)>=OPTIONAL_PENDING_BYTES{self.skipped.fetch_add(1,Ordering::Relaxed);return;}let refs:Vec<_>=msgs.iter().map(Vec::as_slice).collect();if let Ok(frames)=transport::frames(&refs,now){let _=self.enqueue(frames,true,now);}}
 fn pong(&self,msg:Vec<u8>,now:f64)->io::Result<()>{if let Some(tx)=&self.priority{let f=transport::frames(&[&msg],now)?.pop().ok_or_else(||error("empty pong"))?;tx.try_send(f).map_err(|_|error("pong queue unavailable"))}else{self.send(vec![msg],now)}}
 fn chat(&self,id:u32,msg:Vec<u8>,now:f64)->io::Result<()>{let fp=chat_fingerprint(&msg);eprintln!("CHAT_QUEUE recipient={id} packet={fp:016x} owner={} bytes={} uptime={now:.3}",self.chat_owner.load(Ordering::Acquire),msg.len());if self.chat_owner.load(Ordering::Acquire)==id as usize{if let Some(tx)=&self.chat_tx{let frame=transport::frames(&[&msg],now)?.pop().ok_or_else(||error("empty chat"))?;let n=frame.len();if !reserve_bytes(&self.chat_bytes,n,2*1024*1024){eprintln!("CHAT transport stalled recipient={id}; bytes={}",self.chat_bytes.load(Ordering::Relaxed));self.close();return Err(error("chat transport memory budget"));}return tx.send(frame).map_err(|_|{self.chat_bytes.fetch_sub(n,Ordering::AcqRel);error("chat writer unavailable")});}}self.send(vec![msg],now)}
 fn close(&self){let _=self.socket.shutdown(Shutdown::Both);}
}
struct Peer{remote_players:BTreeSet<u32>,apk_proof:Option<(String,f64)>,next_zone:f64,safe_sig:Option<bool>,rad_poison:f32,rad_sig:Option<(u32,u32)>,protection_sig:Option<(i64,u32,u32)>,deferred_chat:std::collections::VecDeque<(usize,String,String)>,deferred_chat_bytes:usize,health_refresh:Option<f64>,hp_prev:f32,hp_calm:f64,login_anchor:Option<([f64;3],f64)>,next_replica:f64,next_hud:f64,identity:VerifiedAccount,player:Player,out:Out,replicas:Replicas,initialized:bool,pending_look:bool,look_refresh_at:f64,last_move_log:f64,last_correction:f64,pending_aim:Option<bool>,aim:bool,pending_move:Option<session::Move>,lock_target:Option<u32>,next_code:f64,code_fails:u8,last_info:f64,last_fireworks:f64,last_anim:f64,last_reload:f64,last_respawn:f64,respawn_at:Option<f64>,ready_at:Option<f64>,bag_notice_at:Option<f64>,door_after_code:Option<(u32,f64)>,lock_refresh:BTreeMap<u32,f64>,lock_reclose:BTreeMap<u32,f64>,seat_viewers:BTreeSet<u32>,mounted:Option<u32>,kick_at:Option<f64>,ac_normal:bool,god:bool,invisible:bool,motion:revoked_state::admin_motion::Mode,list_sig:Vec<u8>,cupboard_sig:Option<(bool,bool,u32)>,last_pvp:f64,next_pvp:f64,ac_evidence:revoked_state::strict_ac::Evidence,plan_piece:Option<usize>}
/*BOTMOVE*/static BOTMV:std::sync::Mutex<std::collections::BTreeMap<u32,(f64,f64)>>=std::sync::Mutex::new(std::collections::BTreeMap::new());
const MAG:i32=2;const RELOAD:f64=2.5;static BOTMAG:std::sync::Mutex<std::collections::BTreeMap<u32,(i32,f64,f64)>>=std::sync::Mutex::new(std::collections::BTreeMap::new());
static BOTDBGT:std::sync::atomic::AtomicU64=std::sync::atomic::AtomicU64::new(0);
/*BOTLEARN*/struct LrnS{cur:[f64;5],best:[f64;5],bs:f64,dealt:f64,taken:f64,shots:u32,hits:u32,fights:u32,loaded:bool}
static LRN:std::sync::Mutex<LrnS>=std::sync::Mutex::new(LrnS{cur:[0.35,220.,1.,0.4,1.],best:[0.35,220.,1.,0.4,1.],bs:-1e9,dealt:0.,taken:0.,shots:0,hits:0,fights:0,loaded:false});
fn lrn_lock()->std::sync::MutexGuard<'static,LrnS>{
 let mut g=LRN.lock().unwrap_or_else(|e|e.into_inner());
 if !g.loaded{g.loaded=true;
  if let Ok(t)=std::fs::read_to_string("bot_learn.json"){if let Ok(v)=serde_json::from_str::<serde_json::Value>(&t){
   let rd=|k:&str|->Option<[f64;5]>{let a=v.get(k)?.as_array()?;if a.len()!=5{return None}let mut o=[0.;5];for i in 0..5{o[i]=a[i].as_f64()?}Some(o)};
   if let (Some(c),Some(b))=(rd("cur"),rd("best")){g.cur=c;g.best=b;g.bs=v.get("bs").and_then(|x|x.as_f64()).unwrap_or(-1e9);g.fights=v.get("fights").and_then(|x|x.as_u64()).unwrap_or(0) as u32;eprintln!("BOTLEARN loaded fights={} best={:?}",g.fights,g.best);}
  }}
 }
 g
}
fn lrn_rnd()->f64{use std::time::{SystemTime,UNIX_EPOCH};let d=SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();let mut x=(d.as_nanos() as u64).wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);x^=x>>33;x=x.wrapping_mul(0xff51afd7ed558ccd);x^=x>>29;((x>>11) as f64)/((1u64<<53) as f64)}
fn lrn_fin(g:&mut LrnS){
 if g.dealt+g.taken<1.{g.shots=0;g.hits=0;return}
 let score=g.dealt-g.taken;g.fights+=1;
 let line=format!("FIGHT n={} params={:?} dealt={:.0} taken={:.0} shots={} hits={} score={:.0} best={:.0}\n",g.fights,g.cur,g.dealt,g.taken,g.shots,g.hits,score,g.bs);
 eprint!("BOTLEARN {}",line);
 if let Ok(mut f)=std::fs::OpenOptions::new().create(true).append(true).open("bot_fights.log"){use std::io::Write;let _=f.write_all(line.as_bytes());}
 if score>=g.bs{g.best=g.cur;g.bs=score}
 g.bs*=0.9;
 let lo=[0.15,140.,0.3,0.1,0.5];let hi=[0.6,380.,1.8,0.8,1.8];
 for i in 0..5{let f=1.+(lrn_rnd()-0.5)*0.24;g.cur[i]=(g.best[i]*f).clamp(lo[i],hi[i]);}
 g.dealt=0.;g.taken=0.;g.shots=0;g.hits=0;
 let j=serde_json::json!({"cur":g.cur.to_vec(),"best":g.best.to_vec(),"bs":g.bs,"fights":g.fights});
 let _=std::fs::write("bot_learn.json",j.to_string());
}
fn learn_p()->[f64;5]{lrn_lock().cur}
fn learn_shot(){lrn_lock().shots+=1;}
fn learn_hit(d:f64){let mut g=lrn_lock();g.hits+=1;g.dealt+=d;if g.dealt+g.taken>=150.{lrn_fin(&mut g)}}
fn learn_taken(d:f64){let mut g=lrn_lock();g.taken+=d;if g.dealt+g.taken>=150.{lrn_fin(&mut g)}}
fn learn_end(){let mut g=lrn_lock();lrn_fin(&mut g)}
/*BOTBRAIN*/#[derive(Clone,Copy)]struct Br{yaw:f64,pitch:f64,vy:f64,air:bool,jt:f64,strafe:f64,st_until:f64,crouch_until:f64,seen_at:f64,los:bool,last:f64,look_sent:f64,cover:Option<[f64;3]>,tp:[f64;3]}
static BRAIN:std::sync::Mutex<std::collections::BTreeMap<u32,Br>>=std::sync::Mutex::new(std::collections::BTreeMap::new());
/*BOTFIRE*/static BOTSHOT:std::sync::Mutex<std::collections::BTreeMap<u32,f64>>=std::sync::Mutex::new(std::collections::BTreeMap::new());
static BOTDEAD:std::sync::Mutex<std::collections::BTreeMap<u32,f64>>=std::sync::Mutex::new(std::collections::BTreeMap::new());struct TestBot{owner:String,player:Player}
struct Runtime{next_bag_sync:f64,structure_hit_at:BTreeMap<u32,f64>,extra_dirty:bool,next_extra_full:f64,next_list:f64,wildlife_motion:bool,wildlife_states:BTreeMap<u32,bool>,wildlife_anim_refresh:f64,wildlife_next_send:f64,replica_error_log:BTreeMap<u32,f64>,world_rockets:Vec<(f64,[f64;3],Option<u32>,Option<(u32,String)>)>,world_charges:Vec<(f64,u32,Option<u32>)>,kits:revoked_state::kits::Kits,game:Game,wire:NetworkWire,visuals:Visuals,peers:BTreeMap<u32,Peer>,next:u32,saves:TestSaves,name:String,capacity:usize,revision:u64,dev:dev_roles::DevGrants,teams:revoked_state::teams::Teams,moderation:Moderation,clock:GameClock,next_clock:f64,hidden:BTreeSet<String>,nicknames:BTreeMap<String,String>,night_poll:revoked_state::game_clock::NightPoll,roles:Roles,bots:BTreeMap<u32,TestBot>,history:revoked_state::social::History,social:bool,zones:revoked_state::pvp::Zones,vehicle_rpcs:BTreeMap<u32,u16>,vehicle_falls:BTreeMap<u32,f64>,next_upkeep:f64,next_cup_sync:f64,list_component:Option<u8>,team_sync:bool,skin_denied:BTreeSet<String>,build_map:revoked_state::building::BuildMap,crate_edits:revoked_state::special::CrateEdits}
impl Runtime{
 fn is_dev(&self,id:&str)->bool{self.dev.contains(id)}
 fn display_name(&self,a:&str,name:&str,normal:bool)->String{let mut n=String::new();if !normal&&self.is_dev(a)&&!self.hidden.contains(&a.to_ascii_uppercase()){n.push_str("<color=#FF2A2A>[DEV]</color> ");}if let Some(t)=self.teams.get(&a.to_ascii_uppercase()){n.push_str(&format!("<color=#9A9A9A>[{}]</color> ",t.name));}n.push_str(name);if n.len()>128 {n=format!("{}{}",self.teams.get(&a.to_ascii_uppercase()).map(|t|format!("[{}] ",t.name)).unwrap_or_default(),name);while n.len()>128{n.pop();}}n}

 fn is_admin(&self,id:&str)->bool{self.is_dev(id)||self.roles.get(id)==Some(Role::Admin)}
 fn can_cmd(&self,p:&Peer,cmd:&str)->bool{dev_roles::allowed(self.is_dev(p.identity.id()),self.roles.get(p.identity.id()),p.ac_normal,cmd)}
 fn admit(&mut self,mut identity:VerifiedAccount,out:Out,now:f64)->io::Result<u32>{
  if stopping()||self.peers.len()>=self.capacity||self.peers.values().any(|p|p.identity.id().eq_ignore_ascii_case(identity.id())){return Err(error("test session already active or capacity"));}
  if self.moderation.ban(identity.id(),unix()?).is_some(){return Err(error("account banned"));}
  let id=self.next;if id>=10000{return Err(error("restart isolated test: player IDs exhausted"));}self.next+=1;/*ADMITID*/eprintln!("ADMIT_ID [{}]",identity.id());
  if let Some(n)=self.nicknames.get(&identity.id().to_ascii_uppercase()){identity.set_local_name(n);}if self.teams.update_nick(&identity.id().to_ascii_uppercase(),identity.name()){self.capture_extra(now);}
  let spawn_index=self.game.spawn_index(id);
  let mut player=match self.saves.get(identity.id())?{
   Some(record)=>self.game.restore_local(id,spawn_index,now,record).map_err(|_|error("cannot restore isolated player"))?,
   None=>self.game.spawn_local(id,spawn_index,now)?,
  };
  let recovered=player.health<=0.;self.game.prepare_login(&mut player,spawn_index,now)?;
  if recovered{self.saves.capture(identity.id(),&player,now)?;eprintln!("LOGIN recovered saved zero HP: player={id}");}eprintln!("LOGIN HP player={id} restored={:.1}",player.health);
  let login_anchor=Some((player.position,now+6.));
  let mut batch=vec![wire::message("Mirror.ObjectSpawnStartedMessage",&[]),network_wire::scene_object()?];batch.extend(self.wire.lucky_spawns().iter().cloned());
  for b in self.bots.values(){batch.push(self.bot_spawn(b)?);}
  batch.push(spawn_wire::spawn_message(&player,identity.id(),&self.display_name(identity.id(),identity.name(),false),true,&self.visuals).map_err(werr)?);batch.push(wire::message("Mirror.ObjectSpawnFinishedMessage",&[]));out.send(batch,now)?;
  self.peers.insert(id,Peer{remote_players:BTreeSet::new(),apk_proof:None,next_zone:now,safe_sig:None,rad_poison:0.,rad_sig:None,protection_sig:None,deferred_chat:Default::default(),deferred_chat_bytes:0,health_refresh:None,hp_prev:100.,hp_calm:0.,login_anchor,next_replica:now+(id%4) as f64*0.1,next_hud:now+(id%5) as f64*0.1,identity,player,out,replicas:Replicas::default(),initialized:false,pending_look:false,look_refresh_at:-1.,last_move_log:-100.,last_correction:-100.,pending_aim:None,aim:false,pending_move:None,lock_target:None,next_code:0.,code_fails:0,last_info:-100.,last_fireworks:-100.,last_anim:-100.,last_reload:-100.,last_respawn:-100.,respawn_at:None,ready_at:Some(now+8.),bag_notice_at:None,door_after_code:None,lock_refresh:BTreeMap::new(),lock_reclose:BTreeMap::new(),seat_viewers:BTreeSet::new(),mounted:None,kick_at:None,ac_normal:false,god:false,invisible:false,motion:Default::default(),list_sig:Vec::new(),cupboard_sig:None,last_pvp:-100.,next_pvp:-100.,ac_evidence:Default::default(),plan_piece:None});Ok(id)
 }
 fn disconnect(&mut self,id:u32,now:f64){if let Some(mut p)=self.peers.remove(&id){
   if p.initialized&&p.player.health<=0.{let _=self.game.drop_dead_loot(&mut p.player,p.identity.name(),now);}
   if let Some(v)=p.mounted{self.vehicle_falls.insert(v,0.);}
   if p.initialized{eprintln!("SAVE HP player={} health={:.1}",id,p.player.health);if self.saves.capture(p.identity.id(),&p.player,now).is_err(){eprintln!("isolated player snapshot failed");}}
   if p.initialized{self.capture_extra(now);}let owned:Vec<_>=self.bots.iter().filter(|(_,b)|b.owner.eq_ignore_ascii_case(p.identity.id())).map(|(&id,_)|id).collect();for bid in owned{self.bots.remove(&bid);for q in self.peers.values(){let _=q.out.send(vec![network_wire::remove(bid,true)],now);}}p.out.close();let msg=network_wire::remove(id,true);for p in self.peers.values_mut(){if p.remote_players.remove(&id){let _=p.out.send(vec![msg.clone()],now);}}}}
 fn dispatch(&mut self,id:u32,cmd:Command,now:f64)->io::Result<u32>{self.dispatch_received(id,cmd,now,now)}
 fn dispatch_received(&mut self,id:u32,cmd:Command,now:f64,arrival:f64)->io::Result<u32>{
  // Keep peer registered on every command error, including failed encoding.
  let Some(mut peer)=self.peers.remove(&id) else{return Err(error("missing session"));};
  if peer.kick_at.is_some(){self.peers.insert(id,peer);return Ok(id);}
  let motion_now=if matches!(&cmd.action,Action::Move(_)){self.game.motion_time(&mut peer.player,arrival,now)}else{now};/*INVSYNC*/let resync=matches!(&cmd.action,Action::Drag(..)|Action::Split(..)|Action::Drop(..)|Action::ExternalDrag(..)|Action::ExternalDrop(..));let result=self.apply(&mut peer,cmd,now,motion_now);if resync&&peer.initialized{if let Ok(m)=(0..34u8).map(|i|self.wire.slot(peer.player.id,&peer.player.slots,i)).collect::<std::io::Result<Vec<_>>>(){let _=peer.out.send(m,now);eprintln!("INVSYNC player={}",peer.player.id);}}let id=peer.player.id;self.peers.insert(id,peer);if let Err(ref e)=result{eprintln!("NET command error; player={id}; uptime={now:.1}; {e}");}Ok(id)
 }
 fn push_teams(&self,p:&Peer,now:f64)->io::Result<()>{let participants:Vec<_>=std::iter::once(p).chain(self.peers.values()).filter(|q|q.initialized).collect();let updates=participants.iter().map(|q|self.wire.display_name_delta(q.player.id,&self.display_name(q.identity.id(),q.identity.name(),q.ac_normal)).map(|m|(q.player.id,m))).collect::<io::Result<Vec<_>>>()?;for q in &participants{let msg=self.wire.team_data(q.player.id,self.teams.get(&q.identity.id().to_ascii_uppercase()))?;let mut batch=vec![msg];for (id,m) in &updates{if *id==q.player.id||q.remote_players.contains(id){batch.push(m.clone());}}let _=q.out.send(batch,now);}Ok(())}
 fn lock_target_for(&self,p:&Peer,target:u32,pos:[f64;3])->Option<u32>{
  let acc=p.identity.id().to_ascii_uppercase();let valid=|id:u32|p.replicas.contains(id)&&self.game.world.get(id).is_some_and(|e|e.health>0.&&self.game.special.can_build(&self.game.world,e.position,&acc))&&self.game.buildings.lock_visual(id).or_else(||self.game.special.lock_visual(id)).is_none()&& ((self.game.buildings.door_reach(id,p.player.position)&&self.game.buildings.door_owner(id,&acc))||(self.game.special.accessible(&self.game.world,id,p.player.position)&&self.game.special.owner(id,&acc)&&self.game.special.boxes.get(&id).is_some_and(|b|/*LOCKTGT*/matches!(b.panel,"bigloot"|"cupboard"|"storage_box"|"storage_box_large"))));
  if valid(target){return Some(target);}self.game.world.visible(p.player.position).ok()?.into_iter().filter(|&id|valid(id)).filter_map(|id|{let e=self.game.world.get(id)?;let d=e.position.iter().zip(pos).map(|(a,b)|(a-b).powi(2)).sum::<f64>().sqrt();(d<4.).then_some((id,d))}).min_by(|a,b|a.1.total_cmp(&b.1)).map(|(id,_)|id)
 }
 fn lock_visual(&mut self,p:&mut Peer,id:u32,mount:bool,now:f64)->io::Result<()> {if let Some((coded,locked))=self.game.buildings.lock_visual(id).or_else(||self.game.special.lock_visual(id)){if let Some(e)=self.game.world.get(id){let mut msgs=self.wire.python_lock_visual(e,coded,locked,mount)?;if let Some(open)=self.game.buildings.door(id){msgs.push(self.wire.door_delta(e,open)?);}for q in std::iter::once(p).chain(self.peers.values_mut()).filter(|q|q.initialized&&q.replicas.contains(id)){if q.out.send(msgs.clone(),now).is_ok(){q.lock_reclose.insert(id,now+0.8);}}}}Ok(())}
 fn door_interact(&mut self,p:&mut Peer,id:u32,now:f64)->io::Result<()> {if !p.replicas.contains(id)||!self.game.buildings.door_reach(id,p.player.position){return Ok(());}let a=p.identity.id().to_ascii_uppercase();if self.game.buildings.keypad(id,&a){p.lock_target=Some(id);return p.out.send(vec![self.wire.rpc(p.player.id,"Oxide.PlayerInteraction$$RpcShowKeypadUI",&[])?],now);}if let Some(opened)=self.game.buildings.toggle_door(id,&a,now){let e=self.game.world.get(id).ok_or_else(||error("door missing"))?;let mut msgs=Vec::new();let lock=self.game.buildings.lock_visual(id).filter(|(_,locked)|*locked);if let Some((coded,_))=lock{msgs.push(self.wire.lock_delta(e,coded,false)?);}msgs.push(self.wire.door_state(e,opened)?);for q in std::iter::once(p).chain(self.peers.values_mut()).filter(|q|q.initialized&&q.replicas.contains(id)){if q.out.send(msgs.clone(),now).is_ok()&&lock.is_some(){q.lock_reclose.insert(id,now+0.7);}}self.capture_extra(now);}Ok(())}
 fn open_box(&mut self,p:&mut Peer,id:u32,now:f64)->io::Result<()> {if self.game.special.parked(id){return self.mount(p,id,now);}if !p.replicas.contains(revoked_state::special::box_world_id(id))||!self.game.special.accessible(&self.game.world,id,p.player.position){return Ok(());}if !self.game.special.allowed(id,&p.identity.id().to_ascii_uppercase()){if self.game.special.keypad(id,&p.identity.id().to_ascii_uppercase()){p.lock_target=Some(id);p.out.send(vec![self.wire.rpc(p.player.id,"Oxide.PlayerInteraction$$RpcShowKeypadUI",&[])?],now)?;}return Ok(());}let acc=p.identity.id().to_ascii_uppercase();let panel=self.game.special.boxes[&id].panel;
 if panel=="sleepingbag"||panel=="decor"{return Ok(());}
 if panel=="snowmachine"{if now-p.last_fireworks<1.{return Ok(());}p.last_fireworks=now;let on={let b=self.game.special.boxes.get_mut(&id).unwrap();b.running=!b.running;b.running};if let Some(e)=self.game.world.get(id){if let Ok(m)=self.wire.snow_status(e,i64::from(on)){let _=p.out.send(vec![m.clone()],now);for q in self.peers.values().filter(|q|q.initialized&&q.replicas.contains(id)){let _=q.out.send(vec![m.clone()],now);}}}eprintln!("SNOWMACHINE id={id} on={on}");self.capture_extra(now);return Ok(());}
 if panel=="fireworks"{if now-p.last_fireworks<3.{return Ok(());}let Some(e)=self.game.world.get(id)else{return Ok(());};let packets=self.wire.comp_rpc_all(e,"System.Void Oxide.Fireworks::RpcStartFireworks()",&[])?;eprintln!("FIREWORKS id={id} packets={}",packets.len());p.last_fireworks=now;p.out.send(packets.clone(),now)?;for q in self.peers.values().filter(|q|q.initialized&&q.replicas.contains(id)){let _=q.out.send(packets.clone(),now);}return Ok(());}
 if panel=="workbench"{let msgs=vec![self.wire.blueprints(&p.player)?,self.wire.rpc(p.player.id,"PlayerBlueprints$$RpcSetPurchasedItems",&[wire::Value::Strings(Some(self.game.catalog.items.keys().cloned().map(Some).collect()))])?,self.wire.rpc(p.player.id,"Oxide.PlayerInteraction$$RpcShowTechTreeUI",&[])?];p.out.send(msgs,now)?;return Ok(());}
 if panel=="cupboard"{let n=self.game.special.authorize_cupboard(id,&acc)?;self.next_cup_sync=0.;p.out.send(vec![self.wire.rpc(p.player.id,"Oxide.PlayerInteraction$$RpcUpdateCupboardInfo",&[wire::Value::I(n as i64)])?],now)?;self.sync_cupboards(Some(p),now,false);}
 if panel=="shop"{self.shop_info(p,id,now)?;if !self.game.special.owner(id,&acc){p.player.open_box=Some(id);return Ok(());}}
 let b=&self.game.special.boxes[&id];let msg=self.wire.loot_panel(p.player.id,revoked_state::special::box_world_id(id),b,&self.game.catalog)?;let mut packets=Vec::new();/*BAG_STILL: no teleport on open*/packets.push(msg);p.out.send(packets,now)?;p.player.open_box=Some(id);if panel=="cupboard"{self.capture_extra(now);}Ok(())}
 fn sync_cupboards(&mut self,current:Option<&mut Peer>,now:f64,consume:bool){let before:std::collections::BTreeMap<_,_>=if consume{self.game.special.boxes.iter().filter(|(_,b)|b.panel=="cupboard").map(|(&id,b)|(id,b.slots.clone())).collect()}else{Default::default()};let changed=self.game.special.update_cupboards(&self.game.world,consume);for id in changed{if let (Some(e),Some(&state))=(self.game.world.get(id),self.game.special.cup_states.get(&id)){if let Ok(msg)=self.wire.cupboard_state(e,state){for q in current.as_deref().into_iter().chain(self.peers.values()).filter(|q|q.initialized&&q.replicas.contains(id)){let _=q.out.send(vec![msg.clone()],now);}}}if let (Some(old),Some(b))=(before.get(&id),self.game.special.boxes.get(&id)){let slots:Vec<_>=(0..b.capacity).filter(|i|old.get(i)!=b.slots.get(i)).collect();for q in current.as_deref().into_iter().chain(self.peers.values()).filter(|q|q.initialized&&q.player.open_box==Some(id)&&self.game.special.allowed(id,&q.identity.id().to_ascii_uppercase())&&self.game.special.accessible(&self.game.world,id,q.player.position)){if let Ok(msgs)=slots.iter().map(|&i|self.wire.loot_slot(q.player.id,b,i)).collect::<io::Result<Vec<_>>>(){let _=q.out.send(msgs,now);}}}}if let Some(p)=current{let hud=self.game.special.cupboard_hud_full(&self.game.world,p.player.position,&p.identity.id().to_ascii_uppercase());if p.cupboard_sig!=Some(hud){if let Ok(m)=self.wire.cupboard_hud_full(p.player.id,hud.0,hud.1,hud.2){if p.out.send(vec![m],now).is_ok(){p.cupboard_sig=Some(hud);}}}}}
 fn shop_info(&self,p:&Peer,id:u32,now:f64)->io::Result<()> {let b=&self.game.special.boxes[&id];let owner=self.game.special.owner(id,&p.identity.id().to_ascii_uppercase());let orders=serde_json::to_string(&b.orders).map_err(io::Error::other)?;p.out.send(vec![self.wire.rpc(p.player.id,"Oxide.PlayerInteraction$$RpcUpdateVendingInfo",&[wire::Value::Bool(owner),wire::Value::Bool(!b.orders.is_empty()),wire::Value::String(Some(orders))])?],now)}
 fn shop_refresh(&self,p:&Peer,id:u32,now:f64)->io::Result<()> {let Some(b)=self.game.special.boxes.get(&id)else{return Ok(());};let Some(e)=self.game.world.get(id)else{return Ok(());};let state=self.wire.vending_state(e,!b.orders.is_empty())?;for q in std::iter::once(&*p).chain(self.peers.values()).filter(|q|q.initialized&&q.replicas.contains(id)){let _=q.out.send(vec![state.clone()],now);if q.player.open_box==Some(id)&&self.game.special.allowed(id,&q.identity.id().to_ascii_uppercase())&&self.game.special.accessible(&self.game.world,id,q.player.position){let _=self.shop_info(q,id,now);}}Ok(())}
 fn box_update(&self,p:Option<&Peer>,id:u32,now:f64)->io::Result<()> {let Some(b)=self.game.special.boxes.get(&id)else{return Ok(());};for q in p.into_iter().chain(self.peers.values()).filter(|q|q.initialized&&q.player.open_box==Some(id)&&self.game.special.allowed(id,&q.identity.id().to_ascii_uppercase())&&(b.panel!="shop"||self.game.special.owner(id,&q.identity.id().to_ascii_uppercase()))&&self.game.special.accessible(&self.game.world,id,q.player.position)){let msgs=(0..b.capacity).map(|i|self.wire.loot_slot(q.player.id,b,i)).collect::<io::Result<Vec<_>>>()?;let _=q.out.send(msgs,now);}Ok(())}
 // Python removes empty backpacks immediately and destroys the replica on all viewers.
 fn remove_empty_container(&mut self,p:&mut Peer,id:u32,now:f64)->io::Result<()> {
  let bag=self.game.special.boxes.get(&id).is_some_and(|b|b.panel=="playerloot");
  if !self.game.special.empty_crate(&mut self.game.world,id,now)?{return Ok(());}
  self.capture_extra(now);
  if p.player.open_box==Some(id){p.player.open_box=None;}
  if bag {eprintln!("BAG remove: id={id}; empty");let msg=network_wire::remove(id,true);for q in std::iter::once(p).chain(self.peers.values_mut()){if q.player.open_box==Some(id){q.player.open_box=None;}if q.replicas.contains(id)&&q.out.send(vec![msg.clone()],now).is_ok(){q.replicas.forget(id);}}}
  Ok(())
 }
 fn box_delta(&self,p:&Peer,id:u32,slots:&[u8],now:f64)->io::Result<()>{let Some(b)=self.game.special.boxes.get(&id)else{return Ok(());};for q in std::iter::once(p).chain(self.peers.values()).filter(|q|q.initialized&&q.player.open_box==Some(id)&&self.game.special.allowed(id,&q.identity.id().to_ascii_uppercase())&&(b.panel!="shop"||self.game.special.owner(id,&q.identity.id().to_ascii_uppercase()))&&self.game.special.accessible(&self.game.world,id,q.player.position)){let msgs=slots.iter().copied().filter(|i|*i<b.capacity).map(|i|self.wire.loot_slot(q.player.id,b,i)).collect::<io::Result<Vec<_>>>()?;let _=q.out.send(msgs,now);}Ok(())}
 fn box_slot(panel:&str,c:&str,i:u8)->Option<(bool,u8)>{if let Some(n)=session::personal_index(c,i){return Some((false,n));}match (panel,c){("loot","loot"|"playerloot") if i<8=>Some((true,i)),("playerloot","playerloot") if i<34=>Some((true,i)),("bigloot","bigloot"|"loot") if i<16=>Some((true,i)),("cupboard","cupboard") if i<10=>Some((true,i)),("shop","shop"|"bigloot") if i<16=>Some((true,i)),("terminal",_) if i<6=>Some((true,i)),("recycler","recycler") if i<5=>Some((true,i)),("recycler","recyclerinput") if i<5=>Some((true,i)),("recycler","recycleroutput") if (5..10).contains(&i)=>Some((true,i)),("furnace","furnace"|"furnaceinput"|"furnacefuel"|"furnaceloot"|"furnaceoutput"|"furnaceresult") if i<5=>Some((true,i)),("turret","turret"|"autoturret"|"turretinput") if i<4=>Some((true,i)),("guntrap","guntrap"|"guntrapinput") if i<1=>Some((true,i)),("anvil","anvil"|"anvilinput"|"anvilresult"|"anviloutput") if i<2=>Some((true,i)),_=>None}}
 fn recycler_anim(&self,p:Option<&Peer>,id:u32,now:f64)->io::Result<()>{let Some(b)=self.game.special.boxes.get(&id)else{return Ok(());};let Some(e)=self.game.world.get(id)else{return Ok(());};let msg=match b.panel{"recycler"=>self.wire.recycler_state(e,b.running)?,"furnace"=>self.wire.furnace_state(e,b.running)?,"loot" if e.kind.as_ref()=="mining_quarry"=>self.wire.quarry_state(e,b.running)?,_=>return Ok(())};for q in p.into_iter().chain(self.peers.values()).filter(|q|q.initialized&&q.replicas.contains(id)){let _=q.out.send(vec![msg.clone()],now);}Ok(())}
 fn capture_extra(&mut self,_now:f64){self.extra_dirty=true;}
 fn snapshot_extra(&mut self,now:f64){let extra=serde_json::json!({"kits":self.kits,"containers":self.game.special.snapshot(&self.game.world,now),"teams":self.teams.snapshot(),"buildings":self.game.buildings.snapshot(),"moderation":self.moderation,"hidden_dev":self.hidden,"nicknames":self.nicknames,"roles":self.roles,"skin_denied":self.skin_denied,"build_map":self.build_map,"crate_edits":self.crate_edits});if self.saves.capture_extra(extra).is_err(){eprintln!("world snapshot failed");}else{self.extra_dirty=false;}}
 fn find_peer(&self,s:&str)->Option<u32>{{if let Ok(id)=s.parse::<u32>(){if self.peers.get(&id).is_some_and(|q|q.initialized&&q.kick_at.is_none()){return Some(id);}}let mut matches=self.peers.iter().filter(|(_,q)|q.initialized&&q.kick_at.is_none()&&q.identity.id().eq_ignore_ascii_case(s));if let Some((&id,_))=matches.next(){return Some(id);}let mut names=self.peers.iter().filter(|(_,q)|q.initialized&&q.kick_at.is_none()&&q.identity.name().eq_ignore_ascii_case(s));let id=names.next().map(|(&id,_)|id)?;names.next().is_none().then_some(id)}}
 fn set_invisible(&self,p:&mut Peer,on:bool,_now:f64)->io::Result<()> {
  if p.invisible==on{return Ok(());}if !p.initialized||p.player.health<=0.||p.mounted.is_some(){return Err(error("Нужен живой персонаж вне транспорта"));}
  p.invisible=on;p.pending_move=None;p.pending_aim=None;p.player.open_box=None;Ok(())
 }
 fn apk_proof_valid(proof:&str)->bool{proof.len()==64&&proof.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b))}
 fn apk_proof_matches(stored:Option<&(String,f64)>,given:&str,now:f64)->bool{Self::apk_proof_valid(given)&&stored.is_some_and(|(value,expires)|now<*expires&&value.len()==given.len()&&value.bytes().zip(given.bytes()).fold(0u8,|d,(a,b)|d|(a^b))==0)}
 fn apk_renew_proof(stored:Option<&mut (String,f64)>,given:&str,now:f64)->bool{
  if !Self::apk_proof_matches(stored.as_deref(),given,now){return false;}
  if let Some((_,expires))=stored{*expires=now+300.;true}else{false}
 }
 fn apk_admin(&mut self,v:serde_json::Value,now:f64)->io::Result<serde_json::Value>{
  use serde_json::json;
  let account=v.get("account").and_then(|x|x.as_str()).ok_or_else(||error("account required"))?;
  let op=v.get("op").and_then(|x|x.as_str()).ok_or_else(||error("operation required"))?;
  let local_net=v.get("net_id").and_then(|x|x.as_u64());
  let game=v.get("game_proof").is_some();
  let id=self.peers.iter().find(|(_,p)|p.initialized&&p.kick_at.is_none()&&p.identity.id().eq_ignore_ascii_case(account)&&self.can_cmd(p,"help")&&(!game||local_net==Some(u64::from(p.player.id)))).map(|(&id,_)|id).ok_or_else(||error("Войдите в игру с привязанным аккаунтом администратора"))?;
  let allowed=["tp","tphere","kick","ban","unban","mute","unmute","banlist","day","night","save","heal","give","items","fly","noclip","speed","invis","kitpvp","clearcopters"];
  let actor=&self.peers[&id];
  if v.get("net_id").is_some()&&local_net!=Some(u64::from(actor.player.id)){return Err(error("Локальный персонаж не совпадает с игровой сессией"));}
  if game {
   let proof=v.get("game_proof").and_then(|x|x.as_str()).ok_or_else(||error("invalid game proof"))?;
   if local_net!=Some(u64::from(actor.player.id))||!self.is_admin(actor.identity.id()){return Err(error("Игровая сессия не подтверждена"));}
   // Refresh only an already authenticated, currently authorized game session.
   if !Self::apk_renew_proof(self.peers.get_mut(&id).and_then(|p|p.apk_proof.as_mut()),proof,now){return Err(error("Игровая сессия не подтверждена"));}
  }
  if op=="logout"&&game{self.peers.get_mut(&id).ok_or_else(||error("Сессия завершена"))?.apk_proof=None;return Ok(json!({"ok":true,"message":"Вы вышли"}));}
  if op=="players"{let p=&self.peers[&id];let observe=local_net.is_some()&&self.is_admin(p.identity.id())&&self.can_cmd(p,"tp");return Ok(json!({"ok":true,"actor":id,"actor_account":p.identity.id(),"actor_name":p.identity.name(),"observer":observe,"fly":p.motion.fly,"noclip":p.motion.noclip,"speed":p.motion.speed,"invisible":p.invisible,"permissions":allowed.iter().filter(|c|self.can_cmd(p,c)).copied().collect::<Vec<_>>(),"players":self.peers.values().filter(|q|q.initialized&&q.kick_at.is_none()).map(|q|{let mut row=json!({"id":q.player.id,"name":q.identity.name()});if observe{row["position"]=json!(q.player.position);}row}).collect::<Vec<_>>()}));}
  if !allowed.contains(&op)||!self.can_cmd(&self.peers[&id],op){return Err(error("Нет прав на это действие"));}
  let args:Vec<String>=serde_json::from_value(v.get("args").cloned().unwrap_or(json!([]))).map_err(io::Error::other)?;
  if args.len()>3||args.iter().any(|x|x.len()>160||x.chars().any(|c|c.is_control())){return Err(error("Некорректные аргументы"));}
  let target=|x:&str|x.parse::<u32>().ok().filter(|n|*n!=id&&self.peers.get(n).is_some_and(|p|p.initialized&&p.kick_at.is_none())).is_some();
  let dur=|x:&str|matches!(x,"30s"|"15m"|"1h"|"24h"|"7d"|"perm");
  let valid=match (op,args.as_slice()){
   ("day"|"night"|"save"|"heal"|"items"|"banlist"|"fly"|"noclip"|"invis"|"kitpvp"|"clearcopters",[])=>true,
   ("fly"|"noclip"|"invis",[v])=>matches!(v.as_str(),"on"|"off"),
   ("speed",[])=>true,
   ("speed",[v])=>revoked_state::admin_motion::Mode::speed_arg(Some(v)).is_ok(),
   ("tp"|"tphere",[t])=>target(t),
   ("kick",[t,_])=>target(t),
   ("ban"|"mute",[t,d,_])=>target(t)&&dur(d),
   ("unban"|"unmute",[t])=>moderation::account(t).is_some(),
   ("give",[t,item,n])=>(target(t)||t.parse::<u32>().ok()==Some(id))&&!item.is_empty()&&item.chars().all(|c|c.is_ascii_alphanumeric()||matches!(c,'.'|'_'|'-'))&&n.parse::<u32>().is_ok_and(|n|n>0&&n<=10000),
   _=>false};
  if !valid{return Err(error("Неверная цель или параметры"));}
  let mut peer=self.peers.remove(&id).ok_or_else(||error("Сессия завершена"))?;
  let mut parts=vec![op];parts.extend(args.iter().map(String::as_str));
  let result=if op=="save"{self.saves.capture(peer.identity.id(),&peer.player,now).map(|_|{self.capture_active(now);self.capture_extra(now);Some("Сохранение поставлено в очередь".into())})}else{self.dev_cmd(&mut peer,&parts,now)};
  self.peers.insert(id,peer);
  let answer=result?.ok_or_else(||error("Действие не выполнено"))?;
  eprintln!("APK_ADMIN actor={id} op={op}");Ok(json!({"ok":true,"message":answer}))
 }
 fn finish_removed_vehicles(&mut self,current:&mut Peer,now:f64){
  let missing=|p:&Peer,g:&Game|p.mounted.is_some_and(|id|g.world.get(id).is_none());
  if missing(current,&self.game){let _=self.exit_seat(current,now);}
  let peers:Vec<_>=self.peers.iter().filter_map(|(&id,p)|missing(p,&self.game).then_some(id)).collect();
  for id in peers{if let Some(mut p)=self.peers.remove(&id){let _=self.exit_seat(&mut p,now);self.peers.insert(id,p);}}
  self.vehicle_falls.retain(|id,_|self.game.world.get(*id).is_some());self.capture_extra(now);
 }
 fn dev_cmd(&mut self,p:&mut Peer,parts:&[&str],now:f64)->io::Result<Option<String>>{if !self.can_cmd(p,parts.first().copied().unwrap_or("")){return Ok(None);}if matches!(parts.first(),Some(&("kick"|"ban"|"unban"|"banlist"|"mute"|"unmute"))){return self.punish_cmd(p,parts,now).map(Some);}
 if p.invisible&&!matches!(parts.first(),Some(&("invis"|"vanish"|"fly"|"noclip"|"speed"|"acnormal"|"tp"|"tpspawn"|"zones"|"spawns"|"time"|"hide"|"name"))){return Err(error("Сначала выключите /invis"));}
 if p.mounted.is_some()&&parts.first()!=Some(&"acnormal"){return Err(error("exit parked vehicle first"));}let response=match parts {
 ["acnormal",mode]=>{let on=match *mode{"on"=>true,"off"=>false,_=>return Err(error("/acnormal on|off"))};if on{if p.invisible{self.set_invisible(p,false,now)?;}p.god=false;p.motion=Default::default();p.plan_piece=None;}p.ac_normal=on;let mut pos=p.player.position;if on{if let Some(h)=self.game.terrain.height(pos[0],pos[2]){pos[1]=pos[1].max(h+0.3);}}self.game.teleport(&mut p.player,pos,now)?;p.pending_move=None;p.out.send(vec![self.wire.force_position(&p.player)?],now)?;format!("Проверки обычного игрока {}",if on{"ВКЛ"}else{"ВЫКЛ"})},
 ["invis"|"vanish"]|["invis"|"vanish",_]=>{let on=dev_roles::toggle(p.invisible,parts.get(1).copied())?;self.set_invisible(p,on,now)?;format!("Режим наблюдения {}",if on{"включён"}else{"выключен"})},
 ["fly"|"noclip"]|["fly"|"noclip",_] | ["speed"] | ["speed",_]=>{if !p.initialized||p.player.health<=0.||p.mounted.is_some(){return Err(error("Нужен живой персонаж вне транспорта"));}let mut mode=p.motion;let label=match parts[0]{"fly"=>{mode.fly=dev_roles::toggle(mode.fly,parts.get(1).copied())?;format!("Полёт: {}",if mode.fly{"ВКЛ"}else{"ВЫКЛ"})},"noclip"=>{mode.noclip=dev_roles::toggle(mode.noclip,parts.get(1).copied())?;format!("Noclip: {}",if mode.noclip{"ВКЛ"}else{"ВЫКЛ"})},_=>{mode.speed=revoked_state::admin_motion::Mode::speed_arg(parts.get(1).copied())?;format!("Скорость x{}",mode.speed)}};let mut pos=p.player.position;if !mode.noclip{if let Some(h)=self.game.terrain.height(pos[0],pos[2]){pos[1]=pos[1].max(h+0.3);}}self.game.teleport(&mut p.player,pos,now)?;p.motion=mode;p.pending_move=None;p.out.send(vec![self.wire.force_position(&p.player)?],now)?;label},
 ["skins",who,mode]=>{let on=match *mode{"on"=>true,"off"=>false,_=>return Err(error("/skins <игрок> on|off"))};let q=if p.identity.id().eq_ignore_ascii_case(who)||p.identity.name().eq_ignore_ascii_case(who)||who.parse::<u32>().ok()==Some(p.player.id){&*p}else{let id=self.find_peer(who).ok_or_else(||error("Игрок не найден"))?;&self.peers[&id]};let account=q.identity.id().to_ascii_uppercase();let name=q.identity.name().to_string();if on{self.skin_denied.remove(&account);}else{self.skin_denied.insert(account);}q.out.send(vec![self.wire.server_chat(q.player.id,if on{"Доступ к крафту со скинами выдан"}else{"Доступ к крафту со скинами отозван"})?],now)?;self.capture_extra(now);format!("Скины для {name}: {}",if on{"выданы"}else{"забраны"})},
 ["god"]|["god",_]=>{p.god=match parts.get(1).copied(){None=>!p.god,Some("on")=>true,Some("off")=>false,_=>return Err(error("/god on|off"))};format!("Годмод {} (PvP и падение)",if p.god{"включён"}else{"выключен"})},
 ["devs"]=>{if !self.dev.owner(p.identity.id()){return Err(error("Только владелец"));}self.dev.list()},
 ["dev",who,mode]=>{if !self.dev.owner(p.identity.id()){return Err(error("Только владелец"));}let on=match *mode{"on"=>true,"off"=>false,_=>return Err(error("/dev <ник|PlayFab ID> on|off"))};let peer=self.find_peer(who);let account=if let Some(id)=peer{self.peers[&id].identity.id().to_ascii_uppercase()}else{moderation::account(who).filter(|a|a.len()>=8).ok_or_else(||error("Игрок не найден; для офлайн используйте PlayFab ID"))?};self.dev.change(p.identity.id(),&account,on)?;if let Some(id)=peer{if let Some(q)=self.peers.get_mut(&id){q.motion=Default::default();q.god=false;q.ac_normal=false;q.plan_piece=None;q.pending_move=None;q.pending_aim=None;q.player.open_box=None;q.list_sig.clear();q.kick_at=Some(now);q.out.close();}}eprintln!("DEV role changed actor={} target={} granted={on}",p.identity.id(),account);format!("DEV {account}: {}. Игроку нужно переподключиться",if on{"выдан"}else{"снят"})},
 ["admin"|"moderator"|"media",who,mode]=>{let role=match parts[0]{"admin"=>Role::Admin,"moderator"=>Role::Moderator,_=>Role::Media};let on=match *mode{"on"=>true,"off"=>false,_=>return Err(error("Укажи on или off"))};let id=self.find_peer(who).ok_or_else(||error("Игрок не найден"))?;let q=&self.peers[&id];let account=q.identity.id().to_ascii_uppercase();let name=q.identity.name().to_string();if self.is_dev(&account){return Err(error("Нельзя изменить DEV"));}self.roles.set(&account,role,on);q.out.send(vec![self.wire.server_chat(id,&format!("Роль {} {}",parts[0],if on{"выдана"}else{"снята"}))?],now)?;self.capture_extra(now);format!("{name}: {} {}",parts[0],if on{"выдана"}else{"снята"})},

 ["kitpvp"]|["kitpvp",_]=>{let id=parts.get(1).filter(|v|!p.identity.id().eq_ignore_ascii_case(v)&&!p.identity.name().eq_ignore_ascii_case(v)).map(|v|self.find_peer(v).ok_or_else(||error("Игрок не найден"))).transpose()?;let (name,left,packets)={let q=if let Some(id)=id{self.peers.get_mut(&id).unwrap()}else{&mut *p};let old=q.player.slots.clone();let left=revoked_state::inventory::dev_kit_pvp(&mut q.player.slots,&self.game.catalog)?;q.player.selected=0;let mut visual=vec![spawn_wire::weapon_delta(&q.player,&self.visuals).map_err(werr)?];if let Some(a)=spawn_wire::armor_delta(q.player.id,&old,&q.player.slots,&self.visuals).map_err(werr)?{visual.push(a);}let mut own=self.wire.slot_delta(q.player.id,&old,&q.player.slots)?;own.extend(visual.clone());q.out.send(own,now)?;self.saves.capture(q.identity.id(),&q.player,now)?;(q.identity.name().to_string(),left,visual)};for (&other,q) in &self.peers{if Some(other)!=id&&q.initialized{let _=q.out.send(packets.clone(),now);}}if id.is_some(){let _=p.out.send(packets,now);}format!("KitPvP выдан {name}; не влезло: {left}")},
 ["time"]=>format!("Игровое время: {:.1} ч (/time <0-24>, /day, /night)",self.clock.hour(now)),
 ["day"]|["night"]|["time",_]=>{let hour=match parts[0]{"day"=>12.,"night"=>0.,_=>parts[1].replace(',',".").parse::<f64>().map_err(|_|error("/time <0-24>"))?};if !self.clock.set(hour,now){return Err(error("некорректное время"));}self.sync_clock(Some(p),now);format!("Время: {:.1} ч",self.clock.hour(now))},
 ["hide"]|["hide",_]=>{let id=p.identity.id().to_ascii_uppercase();let on=match parts.get(1).copied(){None=>!self.hidden.contains(&id),Some("on")=>true,Some("off")=>false,_=>return Err(error("/hide on|off"))};if on{self.hidden.insert(id);}else{self.hidden.remove(&id);}self.capture_extra(now);format!("Префикс DEV {} (команды доступны)",if on{"скрыт"}else{"показан"})},
 ["team"|"тима"|"команда",..]=>return self.team_cmd(p,&parts[1..],now).map(Some),
 ["name",rest @ ..] if !rest.is_empty()=>{let name=revoked_state::playfab::clean_name(&rest.join(" "));if name.is_empty(){return Err(error("/name <ник>"));}p.identity.set_local_name(&name);self.nicknames.insert(p.identity.id().to_ascii_uppercase(),name.clone());self.capture_extra(now);format!("Ник сохранён: {name}. Над головой обновится после респавна")},
 ["item"]|["item","list"]|["items"]=>self.game.catalog.item_page("",1),["item","list",page]=>self.game.catalog.item_page("",page.parse().unwrap_or(1)),["item","search",query,..]=>self.game.catalog.item_page(query,parts.get(3).and_then(|v|v.parse().ok()).unwrap_or(1)),["item",..]|["give",_,..]=>{let (who,rest)=if parts[0]=="give"{(Some(parts[1]),&parts[2..])}else{(None,&parts[1..])};let name=rest.first().copied().unwrap_or("stone.hatchet");let (amount,skin)=revoked_state::inventory::dev_amount_skin(&rest[1.min(rest.len())..])?;let name=self.game.catalog.resolve_item(name).ok_or_else(||error("Предмет не найден (/items)"))?;let item=self.game.catalog.item(name,amount,skin).ok_or_else(||error("Предмет не найден"))?;let id=who.filter(|v|!p.identity.name().eq_ignore_ascii_case(v)&&!p.identity.id().eq_ignore_ascii_case(v)&&v.parse::<u32>().ok()!=Some(p.player.id)).map(|v|self.find_peer(v).ok_or_else(||error("Игрок не найден"))).transpose()?;let q=if let Some(id)=id{self.peers.get_mut(&id).unwrap()}else{&mut *p};let old=q.player.slots.clone();let (left,_)=revoked_state::inventory::give(&mut q.player.slots,&self.game.catalog,&item,false).map_err(|_|error("Не удалось выдать предмет"))?;q.out.send(self.wire.slot_delta(q.player.id,&old,&q.player.slots)?,now)?;self.saves.capture(q.identity.id(),&q.player,now)?;format!("Выдано {}: {} x{} (не влезло: {left})",q.identity.name(),item.name,amount-left)},
 ["cols"]=>self.game.scene.describe_manual(),
 ["delcol"]=>format!("Преграда #{} удалена",self.game.scene.remove_manual(p.player.position)?),
 ["col",..]|["wall",..]=>{let wall=parts[0]=="wall";if !p.initialized||parts.len()<2||parts.len()>(if wall{4}else{3}){return Err(error("/col <радиус> [высота]; /wall <длина> [толщина] [высота]"));}let n=|i:usize,d:f64|->io::Result<f64>{parts.get(i).map(|v|v.parse::<f64>().map_err(|_|error("Некорректный размер"))).transpose().map(|v|v.unwrap_or(d))};let size=n(1,0.)?;let thick=if wall{n(2,0.6)?}else{0.6};let h=n(if wall{3}else{2},6.)?;let i=self.game.scene.add_manual(p.player.position,Game::yaw(&p.player),wall,size,thick,h)?;format!("Преграда #{i} добавлена")},
 ["map"]=>self.build_map.describe(),
 ["map",index,name]=>{let index=index.parse::<i64>().map_err(|_|error("/map <0-127> <piece|auto>"))?;self.build_map.set(index,name)?;self.capture_extra(now);format!("Карта построек: {}",self.build_map.describe())},
 ["createpos"]|["createpos",_]=>{if !p.initialized||!self.zones.crate_zone(p.player.position){return Err(error("Встаньте в городе, радтауне или на заправке"));}let kind=parts.get(1).copied().unwrap_or("1").parse::<u8>().map_err(|_|error("/createpos 1|2"))?;let i=self.crate_edits.add(&mut self.game.special,&mut self.game.world,&self.game.catalog,self.game.rate,kind,p.player.position)?;self.capture_extra(now);format!("Точка ящика #{i} создана")},
 ["delpos"]=>{if !p.initialized||!self.zones.crate_zone(p.player.position){return Err(error("Встаньте в городе, радтауне или на заправке"));}let (i,id)=self.crate_edits.remove_nearest(&mut self.game.special,&mut self.game.world,p.player.position)?;for q in std::iter::once(&mut *p).chain(self.peers.values_mut()){if q.player.open_box==Some(id){q.player.open_box=None;}}self.capture_extra(now);format!("Точка ящика #{i} удалена")},
 ["piece"]|["piece",_]=>{if let Some(name)=parts.get(1){p.plan_piece=revoked_state::building::plan_piece(name)?;}format!("Деталь плана: {}",revoked_state::building::plan_piece_name(p.plan_piece))},
 ["respawn"]=>{self.respawn_inner(p,None,now,true)?;"Возрождение выполнено".into()},
 ["place"|"build"|"поставить",name]=>{let old=p.player.slots.clone();let id=self.game.dev_place(&mut p.player,&p.identity.id().to_ascii_uppercase(),name)?;self.saves.capture(p.identity.id(),&p.player,now)?;self.capture_extra(now);let mut msgs=self.wire.slot_delta(p.player.id,&old,&p.player.slots)?;let visual=spawn_wire::weapon_delta(&p.player,&self.visuals).map_err(werr)?;msgs.push(visual.clone());p.out.send(msgs,now)?;for q in self.peers.values().filter(|q|q.initialized){let _=q.out.send(vec![visual.clone()],now);}format!("Поставлено: {name} (netId={id})")},
 ["upgrade"]|["upgrade",_]=>{let target=parts.get(1).map(|s|s.parse::<u32>().map_err(|_|error("/upgrade [netId]"))).transpose()?;let id=self.game.dev_upgrade(p.player.position,target)?;self.capture_extra(now);self.next_cup_sync=0.;let e=self.game.world.get(id).ok_or_else(||error("missing piece"))?;let mut msgs=vec![self.wire.piece_health(e)?];msgs.extend(self.wire.piece_grade(e,true)?);for q in std::iter::once(&*p).chain(self.peers.values()).filter(|q|q.initialized&&q.replicas.contains(id)){let _=q.out.send(msgs.clone(),now);}format!("Улучшено: netId={id}, уровень {}, HP {:.0}",e.grade+1,e.health)},
 ["zone","safe"]|["zone","safe",_]=>{let r=parts.get(2).map(|s|s.parse::<f64>().map_err(|_|error("/zone safe [5-600]"))).transpose()?.unwrap_or(60.);let name=self.zones.add_safe(p.player.position,r)?;format!("Безопасная зона {name}, радиус {r:.0} м")},
 ["delzone",name]=>{self.zones.remove_manual(name)?;format!("Зона {name} удалена")},
 ["zones"]=>{let rows=self.zones.descriptions();format!("Зоны ({}): {}",rows.len(),rows.join("; "))},
 ["teamsync",mode]=>{self.team_sync=match *mode{"on"=>true,"off"=>false,_=>return Err(error("/teamsync on|off"))};format!("Состав тимы при входе: {}",mode)},
 ["workbench"]=>{let id=self.game.special.spawn_owned(&mut self.game.world,"workbench",p.player.position,Game::yaw(&p.player),&p.identity.id().to_ascii_uppercase())?;self.capture_extra(now);format!("Верстак {id}")},
 ["items",q]=>self.game.catalog.item_page(q,1),["items",q,page]=>self.game.catalog.item_page(q,page.parse().unwrap_or(1)),
 ["prefabs"]|["prefabs",_ ]=>{let q=parts.get(1).copied().unwrap_or("");let names=self.game.world.iter().map(|e|e.prefab.as_ref()).filter(|n|n.contains(q)).collect::<BTreeSet<_>>();names.into_iter().take(15).collect::<Vec<_>>().join(", ")},
 ["spawns"]=>{let rows=self.game.spawns.iter().enumerate().map(|(i,s)|format!("{}. {} ({:.0},{:.0},{:.0})",i+1,s.name,s.pos[0],s.pos[1],s.pos[2])).collect::<Vec<_>>();format!("Спавны: {}. /tpspawn <№|имя>, /delspawn <№|имя>",rows.join("; "))},
 ["addspawn",rest @ ..]=>{let name=self.game.spawns.add(&rest.join(" "),p.player.position)?;format!("Спавн \"{name}\" сохранён (всего {})",self.game.spawn_count())},
 ["delspawn",rest @ ..]=>{let name=self.game.spawns.remove(&rest.join(" "))?;format!("Спавн \"{name}\" удалён")},
 ["spawn"]|["tpspawn",_,..]=>{let i=if parts.len()==1{self.game.spawn_index(p.player.id)}else{self.game.spawns.index(&parts[1..].join(" ")).ok_or_else(||error("/tpspawn <№|имя>"))?};let spawn=self.game.spawns.get(i).ok_or_else(||error("spawn index"))?;let name=spawn.name.clone();let pos=if parts.len()==1{self.game.spawn_position(i)?}else{spawn.pos};self.game.teleport(&mut p.player,pos,now)?;p.out.send(vec![self.wire.force_position(&p.player)?],now)?;format!("Телепорт на спавн {name}")},
 ["tp",who]=>{let id=self.find_peer(who).ok_or_else(||error("player not found"))?;let pos=self.peers[&id].player.position;self.game.teleport(&mut p.player,pos,now)?;p.out.send(vec![self.wire.force_position(&p.player)?],now)?;"Teleported".into()},
 ["tphere",who]=>{let id=self.find_peer(who).ok_or_else(||error("player not found"))?;let q=self.peers.get_mut(&id).unwrap();if q.mounted.is_some(){return Err(error("player is seated"));}self.game.teleport(&mut q.player,p.player.position,now)?;q.out.send(vec![self.wire.force_position(&q.player)?],now)?;"Teleported".into()},
 ["bringall"]=>{let mut n=0;for q in self.peers.values_mut().filter(|q|q.initialized&&q.mounted.is_none()){self.game.teleport(&mut q.player,p.player.position,now)?;let _=q.out.send(vec![self.wire.force_position(&q.player)?],now);n+=1;}format!("Teleported {n}")},

 ["clear"]|["clear",_]=>{let id=parts.get(1).filter(|v|!p.identity.name().eq_ignore_ascii_case(v)&&!p.identity.id().eq_ignore_ascii_case(v)).map(|v|self.find_peer(v).ok_or_else(||error("Игрок не найден"))).transpose()?;let (name,packets)={let q=if let Some(id)=id{self.peers.get_mut(&id).unwrap()}else{&mut *p};let old=q.player.slots.clone();q.player.slots.clear();let mut packets=vec![spawn_wire::weapon_delta(&q.player,&self.visuals).map_err(werr)?];if let Some(msg)=spawn_wire::armor_delta(q.player.id,&old,&q.player.slots,&self.visuals).map_err(werr)?{packets.push(msg);}let mut own=self.wire.slot_delta(q.player.id,&old,&q.player.slots)?;own.extend(packets.clone());q.out.send(own,now)?;self.saves.capture(q.identity.id(),&q.player,now)?;(q.identity.name().to_string(),packets)};for (&other,q) in &self.peers{if Some(other)!=id&&q.initialized{let _=q.out.send(packets.clone(),now);}}if id.is_some(){let _=p.out.send(packets,now);}format!("Инвентарь {name} очищен")},
 ["repair"]|["ammo"]=>{if p.player.selected<0{return Err(error("no selected item"));}let old=p.player.slots.clone();let i=p.player.slots.get_mut(&(24+p.player.selected as u8)).ok_or_else(||error("no item"))?;let d=&self.game.catalog.items[&i.name];if parts[0]=="repair"{i.durability=d.durability;}else{i.ammo=d.ammo;}p.out.send(self.wire.slot_delta(p.player.id,&old,&p.player.slots)?,now)?;"Updated".into()},
 ["starter"]=>{let old=p.player.slots.clone();for (slot,name) in [(24,"stone.hatchet"),(25,"torch")]{if !p.player.slots.contains_key(&slot){p.player.slots.insert(slot,self.game.catalog.item(name,1,-1).ok_or_else(||error("starter item"))?);}}p.out.send(self.wire.slot_delta(p.player.id,&old,&p.player.slots)?,now)?;"Starter items".into()},
 ["coins"]=>format!("Virtual coins: {}",p.player.coins),
 ["coins"|"givecoins",who,count]=>{let n=count.parse::<u32>().ok().filter(|n|*n<=1_000_000).ok_or_else(||error("amount"))?;let q=if p.identity.id().eq_ignore_ascii_case(who)||p.identity.name().eq_ignore_ascii_case(who){p}else{let id=self.find_peer(who).ok_or_else(||error("player not found"))?;self.peers.get_mut(&id).unwrap()};q.player.coins=if parts[0]=="coins"{n}else{q.player.coins.saturating_add(n).min(1_000_000)};q.out.send(vec![self.wire.balance(&q.player)?],now)?;format!("{}: баланс {} монет",q.identity.name(),q.player.coins)},
 ["buggy"]|["copter"]=>{let id=self.game.special.spawn_owned(&mut self.game.world,parts[0],p.player.position,Game::yaw(&p.player),&p.identity.id().to_ascii_uppercase())?;self.finish_removed_vehicles(p,now);self.capture_active(now);format!("Vehicle {id}")},
 ["clearcopters"]=>{if !self.is_dev(p.identity.id()){return Err(error("Только DEV"));}let ids=self.game.special.vehicle_ids("copter");for id in &ids{self.game.special.remove_vehicle(&mut self.game.world,*id);}self.finish_removed_vehicles(p,now);self.capture_active(now);format!("Удалено коптеров: {}",ids.len())},
 ["bag"]=>{let id=self.game.special.spawn_owned(&mut self.game.world,"sleeping_bag",p.player.position,Game::yaw(&p.player),&p.identity.id().to_ascii_uppercase())?;self.capture_active(now);format!("Sleeping bag {id}")},
 ["hp"]=>{p.out.send(vec![self.wire.vitals(&p.player)?],now)?;format!("HP {:.0}/100, еда {:.0}, вода {:.0}, годмод {}",p.player.health,p.player.hunger,p.player.thirst,if p.god{"ВКЛ"}else{"выкл"})},
 ["heal"]|["heal",_]=>{let id=parts.get(1).filter(|v|!p.identity.name().eq_ignore_ascii_case(v)&&!p.identity.id().eq_ignore_ascii_case(v)).map(|v|self.find_peer(v).ok_or_else(||error("Игрок не найден"))).transpose()?;let q=if let Some(id)=id{self.peers.get_mut(&id).unwrap()}else{&mut *p};if q.player.health<=0.{return Err(error("Сначала возрождение"));}q.player.health=100.;q.player.hunger=100.;q.player.thirst=100.;q.out.send(vec![self.wire.vitals(&q.player)?],now)?;format!("Вылечен {}",q.identity.name())},
 ["healall"]=>{let mut n=0;for q in std::iter::once(&mut *p).chain(self.peers.values_mut()).filter(|q|q.initialized&&q.player.health>0.){q.player.health=100.;q.player.hunger=100.;q.player.thirst=100.;let _=q.out.send(vec![self.wire.vitals(&q.player)?],now);n+=1;}format!("Вылечено игроков: {n}")},
 ["recycler"]|["переработчик"]=>{let id=self.game.special.spawn_recycler(&mut self.game.world,p.player.position,Game::yaw(&p.player))?;self.capture_active(now);self.saves.capture(p.identity.id(),&p.player,now)?;format!("Recycler {id}")},
 ["cupboard"]|["vending"]=>{let kind=if parts[0]=="cupboard"{"cupboard"}else{"vending_machine"};let id=self.game.special.spawn_owned(&mut self.game.world,kind,p.player.position,Game::yaw(&p.player),&p.identity.id().to_ascii_uppercase())?;self.capture_active(now);format!("{kind} {id}")},
 ["box"] if p.player.open_box.is_some()=>{let id=p.player.open_box.unwrap();if !self.game.special.allowed(id,&p.identity.id().to_ascii_uppercase())||!self.game.special.accessible(&self.game.world,id,p.player.position){return Err(error("Контейнер недоступен"));}let b=&self.game.special.boxes[&id];if !matches!(b.panel,"loot"|"bigloot"){return Err(error("Только обычные ящики"));}let rows=b.slots.values().enumerate().map(|(i,it)|format!("{}. {} x{}",i+1,it.name,it.amount)).collect::<Vec<_>>();format!("Ящик {}/{}: {}",b.slots.len(),b.capacity,if rows.is_empty(){"пусто".into()}else{rows.join(", ")})},
 ["take",..]|["put",..]=>{let id=p.player.open_box.ok_or_else(||error("Сначала откройте ящик"))?;if p.player.health<=0.||!p.replicas.contains(id)||!self.game.special.allowed(id,&p.identity.id().to_ascii_uppercase())||!self.game.special.accessible(&self.game.world,id,p.player.position){return Err(error("Контейнер недоступен"));}let old=p.player.slots.clone();let result=if parts[0]=="take"{if parts.len()>2{return Err(error("/take [строка]"));}let row=parts.get(1).map(|s|s.parse::<usize>().map_err(|_|error("/take [строка]"))).transpose()?;let n=self.game.special.chat_take(id,&mut p.player.slots,&self.game.catalog,row)?;format!("Взято: {n}")}else{if parts.len()>3{return Err(error("/put [слот 1-30] [кол-во]"));}let slot=match parts.get(1){Some(s)=>s.parse::<u8>().ok().and_then(|i|i.checked_sub(1)).filter(|i|*i<30).ok_or_else(||error("slot"))?,None if p.player.selected>=0=>24+p.player.selected as u8,_=>return Err(error("Нет предмета в руке"))};let amount=parts.get(2).map(|s|s.parse::<u32>().map_err(|_|error("amount"))).transpose()?;let(name,n)=self.game.special.chat_put(id,&mut p.player.slots,&self.game.catalog,slot,amount)?;format!("Положено: {name} x{n}")};self.saves.capture(p.identity.id(),&p.player,now)?;p.out.send(self.wire.slot_delta(p.player.id,&old,&p.player.slots)?,now)?;self.box_update(Some(p),id,now)?;if self.game.special.boxes.get(&id).is_some_and(|b|b.panel=="cupboard"){self.sync_cupboards(Some(p),now,false);self.capture_extra(now);}if self.game.special.empty_crate(&mut self.game.world,id,now)?{p.player.open_box=None;}if p.player.selected>=0&&old.get(&(24+p.player.selected as u8))!=p.player.slots.get(&(24+p.player.selected as u8)){let msg=spawn_wire::weapon_delta(&p.player,&self.visuals).map_err(werr)?;self.bot_broadcast(p,vec![msg],now);}self.capture_extra(now);result},
 ["box"]=>{let id=self.game.special.spawn_storage(&mut self.game.world,p.player.position,Game::yaw(&p.player),&p.identity.id().to_ascii_uppercase())?;self.capture_active(now);format!("Storage {id}")},
 ["furnace"]|["anvil"]=>{let id=self.game.special.spawn_station(&mut self.game.world,parts[0],p.player.position,Game::yaw(&p.player))?;self.capture_active(now);format!("{} {id}",parts[0])},
 ["delcycler"]=>{let id=self.game.special.delete_recycler(&mut self.game.world,p.player.position)?;for q in std::iter::once(&mut *p).chain(self.peers.values_mut()){if q.player.open_box==Some(id){q.player.open_box=None;}}self.capture_extra(now);format!("Переработчик {id} убран")},
 ["animal",kind]=>{let mut pos=p.player.position;pos[0]+=3.;pos[1]=self.game.terrain.height(pos[0],pos[2]).ok_or_else(||error("terrain"))?;let id=self.game.special.spawn_animal(&mut self.game.world,kind,pos)?;format!("Animal {kind} {id}")},
 ["crates"]=>{let n=self.game.special.reset_crates(&mut self.game.world,&self.game.catalog,self.game.rate)?;self.capture_active(now);format!("Crates reset: {n}")},

 _=>return Ok(None)};Ok(Some(response.chars().take(900).collect()))}
 fn bot_spawn(&self,b:&TestBot)->io::Result<Vec<u8>>{spawn_wire::spawn_message(&b.player,&format!("TESTBOT-{}",b.player.id),"TestBot",false,&self.visuals).map_err(werr)}
 fn bot_cmd(&mut self,p:&Peer,parts:&[&str],now:f64)->io::Result<String>{let owner=p.identity.id().to_ascii_uppercase();let ids:Vec<_>=self.bots.iter().filter(|(_,b)|b.owner==owner).map(|(&id,_)|id).collect();match parts{
  ["spawnbot"]|["spawnbot",_]=>{if self.bots.len()>=8||self.next>=10000{return Err(error("Лимит тестовых ботов"));}let hp=parts.get(1).map(|v|v.parse::<f32>().ok().filter(|n|n.is_finite()&&(1.0..=100000.0).contains(n)).ok_or_else(||error("HP 1–100000"))).transpose()?.unwrap_or(100.);let id=self.next;let mut player=self.game.spawn_local(id,self.game.spawn_index(id),now)?;player.slots.clear();player.selected=-1;player.health=hp;let a=Game::yaw(&p.player).to_radians();let [x,y,z]=p.player.position;let x=x+a.sin()*3.;let z=z+a.cos()*3.;let floor=self.game.terrain.height(x,z).ok_or_else(||error("terrain"))?;self.game.teleport(&mut player,[x,y.max(floor+0.3),z],now)?;let b=TestBot{owner,player};let msg=self.bot_spawn(&b)?;self.next+=1;self.bots.insert(id,b);self.bot_broadcast(p,vec![wire::message("Mirror.ObjectSpawnStartedMessage",&[]),msg,wire::message("Mirror.ObjectSpawnFinishedMessage",&[])],now);Ok(format!("TestBot создан: netId={id}, HP={hp} (тест визуализации)"))},
  ["removebot"]=>{for id in &ids{self.bots.remove(id);}self.bot_broadcast(p,ids.iter().map(|id|network_wire::remove(*id,true)).collect(),now);Ok(format!("Удалено ботов: {}",ids.len()))},
  ["botarmor"]|["botarmor",_]=>{if ids.is_empty(){return Err(error("Сначала /spawnbot"));}let mode=parts.get(1).copied().unwrap_or("toggle");if !matches!(mode,"on"|"off"|"toggle"){return Err(error("/botarmor on|off"));}let mut packets=Vec::new();for id in &ids{let b=self.bots.get_mut(id).unwrap();let old=b.player.slots.clone();let on=mode=="on"||(mode=="toggle"&&!old.contains_key(&30));for (slot,name) in [(30,"metal.helmet"),(31,"metal.chestplate"),(32,"metal.leggings"),(33,"metal.boots")]{if on{b.player.slots.insert(slot,self.game.catalog.item(name,1,-1).ok_or_else(||error("armor catalog"))?);}else{b.player.slots.remove(&slot);}}if let Some(packet)=spawn_wire::armor_delta(*id,&old,&b.player.slots,&self.visuals).map_err(werr)?{packets.push(packet);}}self.bot_broadcast(p,packets,now);Ok(format!("Экипировка обновлена: {} ботов",ids.len()))},
  ["botitem",name]=>{if ids.is_empty(){return Err(error("Сначала /spawnbot"));}let it=if *name=="off"{None}else{Some(self.game.catalog.item(name,1,-1).ok_or_else(||error("Предмет не найден"))?)};let mut packets=Vec::new();for id in &ids{let b=self.bots.get_mut(id).unwrap();if let Some(it)=&it{b.player.slots.insert(24,it.clone());b.player.selected=0;}else{b.player.slots.remove(&24);b.player.selected=-1;}packets.push(spawn_wire::weapon_delta(&b.player,&self.visuals).map_err(werr)?);}self.bot_broadcast(p,packets,now);Ok(format!("Предмет обновлён: {} ботов",ids.len()))},
  _=>Err(error("/spawnbot [HP] | /botarmor on|off | /botitem <имя|off> | /removebot"))}}
 fn bots_tick(&mut self,now:f64){
 const RANGE:f64=25.;const EVERY:f64=1.0;const CHANCE:u64=40;const DMG:f32=20.;
 let ids:Vec<u32>=self.bots.keys().copied().collect();
 for id in ids{/*BOTCORPSE*/{let alive=self.bots.get(&id).map(|b|b.player.health>0.).unwrap_or(false);let t0=BOTDEAD.lock().unwrap_or_else(|e|e.into_inner()).get(&id).copied();if alive{BOTDEAD.lock().unwrap_or_else(|e|e.into_inner()).remove(&id);}else if let Some(t0)=t0{if now-t0>5.0{self.bots.remove(&id);BOTDEAD.lock().unwrap_or_else(|e|e.into_inner()).remove(&id);let pkt=network_wire::remove(id,true);for q in self.peers.values().filter(|q|q.initialized){let _=q.out.send(vec![pkt.clone()],now);}continue;}}}
  let Some(b)=self.bots.get(&id)else{continue};
  let owner=b.owner.clone();let bpos=b.player.position;/*BOTDBG*/
  {let t=now as u64;if BOTDBGT.swap(t,std::sync::atomic::Ordering::Relaxed)!=t{
   let wn=b.player.slots.get(&(24+b.player.selected.max(0) as u8)).map(|i|i.name.as_str().to_string()).unwrap_or_default();
   let st=match self.peers.values().find(|q|q.identity.id().eq_ignore_ascii_case(&owner)){None=>"no_target".to_string(),Some(q)=>{let d=bpos.iter().zip(q.player.position).map(|(a,b)|(a-b).powi(2)).sum::<f64>().sqrt();format!("init={} resp={} hp={:.0} inv={} god={} mnt={} safe={} dist={:.1}",q.initialized,q.respawn_at.is_some(),q.player.health,q.invisible,q.god,q.mounted.is_some(),self.zones.safe(q.player.position),d)}};
   eprintln!("BOTDBG bot={} bothp={:.0} weapon=[{}] {}",id,b.player.health,wn,st);}}
  if b.player.health<=0.{continue}
  let Some(tid)=self.peers.iter().find(|(_,q)|q.identity.id().eq_ignore_ascii_case(&owner)).map(|(&i,_)|i)else{continue};
  let (tpos,ok)={let q=&self.peers[&tid];(q.player.position,q.initialized&&q.respawn_at.is_none()&&q.player.health>0.&&!q.invisible&&!q.god&&q.mounted.is_none())};
  if !ok||self.zones.safe(tpos){continue}
  let dist=bpos.iter().zip(tpos).map(|(a,b)|(a-b).powi(2)).sum::<f64>().sqrt();
  if dist>RANGE{continue}/*BOTRANGE*/
  let a0=[bpos[0],bpos[1]+1.6,bpos[2]];let b0=[tpos[0],tpos[1]+1.2,tpos[2]];
  let n=(dist/4.).ceil().max(1.) as usize;
  let clear=(0..n).all(|i|{let a:[f64;3]=std::array::from_fn(|k|a0[k]+(b0[k]-a0[k])*i as f64/n as f64);let b:[f64;3]=std::array::from_fn(|k|a0[k]+(b0[k]-a0[k])*(i+1) as f64/n as f64);!self.game.scene.blocks_ray(a,b)&&!self.game.buildings.blocked_except(&self.game.world,a,b,None)});
  if !clear{continue}
  /*BOTSHOOT2*//*BOTMAGFIX*/let (ammo,rel,next)={let mut m=BOTMAG.lock().unwrap_or_else(|e|e.into_inner());*m.entry(id).or_insert((MAG,0.,now+0.8))};
  if rel>0.{if now<rel{continue}let mut m=BOTMAG.lock().unwrap_or_else(|e|e.into_inner());m.insert(id,(MAG,0.,now+0.4));continue}
  if now<next{continue}if !Self::bot_aim_ready(id,bpos,tpos,now){continue}
  /*BOTATK*/let wname=self.bots[&id].player.slots.get(&(24+self.bots[&id].player.selected.max(0) as u8)).map(|i|i.name.as_str().to_string()).unwrap_or_default();
  let (atk_dmg,atk_cd):(f32,f64)=match wname.as_str(){"hunting.rifle"=>(85.,1.10),"assault.rifle"=>(34.,0.105),"shotgun"=>(85.,0.65),"revolver"=>(59.5,0.28),_=>continue};
  if ammo<=0{{let mut m=BOTMAG.lock().unwrap_or_else(|e|e.into_inner());m.insert(id,(0,now+RELOAD,0.));}self.bot_fx(id,"PlayerWeapon$$RpcReload",now);continue}
  {let mut m=BOTMAG.lock().unwrap_or_else(|e|e.into_inner());m.insert(id,(ammo-1,0.,now+atk_cd));}
  if let Ok(m)=self.wire.rpc(id,"PlayerWeapon$$RpcSetAim",&[wire::Value::Bool(true)]){for q in self.peers.values().filter(|q|q.initialized){let _=q.out.send(vec![m.clone()],now);}}self.bot_fx(id,"PlayerWeapon$$RpcFireAnim",now);
  let r=((now*1000.) as u64).wrapping_mul(2654435761)%100;
  let chance:u64=if dist<=10.{60}else{(60.-(dist-10.)*3.).max(15.) as u64};
  Self::bot_spread(id);let (hitq,errd,missd)=Self::bot_aim_hit(id,bpos,tpos);Self::bot_recoil(id);learn_shot();eprintln!("BOTFIRE bot={} ammo={} dist={:.1} err={:.1}deg miss={:.2}m hit={}",id,ammo-1,dist,errd,missd,hitq);
  if hitq{learn_hit(atk_dmg as f64);let _=self.bot_shoot(id,tid,atk_dmg*0.5/*BOTDMG*/,now);}
 }
 }
 fn bots_move(&mut self,now:f64){
 let ids:Vec<u32>=self.bots.keys().copied().collect();
 for id in ids{
  let Some(b)=self.bots.get(&id)else{continue};
  if b.player.health<=0.{continue}
  let owner=b.owner.clone();let pos=b.player.position;
  let Some(tpos)=self.peers.values().find(|q|q.identity.id().eq_ignore_ascii_case(&owner)&&q.initialized&&q.respawn_at.is_none()).map(|q|q.player.position)else{continue};
  let (last,jt)={let mut m=BOTMV.lock().unwrap_or_else(|e|e.into_inner());*m.entry(id).or_insert((now,now))};
  let dt=now-last;if dt<0.1{continue}
  let dx=tpos[0]-pos[0];let dz=tpos[2]-pos[2];let d=dx.hypot(dz).max(0.01);
  let (ux,uz)=(dx/d,dz/d);
  let (mx,mz,sp)=if d>12.{(ux,uz,5.5)}else{(-uz,ux,4.0)};
  let step=sp*dt.min(0.3);
  let nx=pos[0]+mx*step;let nz=pos[2]+mz*step;
  let ground=self.game.terrain.height(nx,nz).unwrap_or(pos[1]);
  let u=((now-jt)/0.6).clamp(0.,1.);
  let y=ground+if now-jt<0.6{1.2*4.*u*(1.-u)}else{0.};
  let jt2=if now-jt>2.5{now}else{jt};
  {let mut m=BOTMV.lock().unwrap_or_else(|e|e.into_inner());m.insert(id,(now,jt2));}
  if let Some(b)=self.bots.get_mut(&id){b.player.position=[nx,y,nz];}
  let yaw=dx.atan2(dz).to_degrees();
  let m=revoked_state::session::Move{state:0,position:[nx,y,nz],direction:[mx,0.,mz],velocity:[mx*sp,0.,mz*sp],yaw};
  if let Ok(pkt)=self.wire.moved(id,&m){for q in self.peers.values().filter(|q|q.initialized){let _=q.out.send(vec![pkt.clone()],now);}}
 }
 }
 fn bot_fx(&self,bid:u32,rpc:&str,now:f64){if let Ok(m)=self.wire.rpc(bid,rpc,&[]){for q in self.peers.values().filter(|q|q.initialized){let _=q.out.send(vec![m.clone()],now);}}}
 fn bot_rnd(id:u32,now:f64,salt:u64)->f64{let mut x=((now*1000.) as u64).wrapping_add((id as u64).wrapping_mul(7919)).wrapping_add(salt.wrapping_mul(104729));x=x.wrapping_mul(6364136223846793005).rotate_left(21)^0x9E3779B97F4A7C15;x=x.wrapping_mul(2862933555777941757);((x>>11) as f64)/((1u64<<53) as f64)}
 fn bot_los(&self,a0:[f64;3],b0:[f64;3])->bool{let d=((b0[0]-a0[0]).powi(2)+(b0[1]-a0[1]).powi(2)+(b0[2]-a0[2]).powi(2)).sqrt();let n=(d/4.).ceil().max(1.) as usize;(0..n).all(|i|{let a:[f64;3]=std::array::from_fn(|k|a0[k]+(b0[k]-a0[k])*i as f64/n as f64);let b:[f64;3]=std::array::from_fn(|k|a0[k]+(b0[k]-a0[k])*(i+1) as f64/n as f64);!self.game.scene.blocks_ray(a,b)&&!self.game.buildings.blocked_except(&self.game.world,a,b,None)})}
 /*BOTAIM*/fn bot_rn2()->f64{use std::sync::atomic::{AtomicU64,Ordering::Relaxed};static C:AtomicU64=AtomicU64::new(88172645463325252);let mut x=C.load(Relaxed);x^=x<<13;x^=x>>7;x^=x<<17;C.store(x,Relaxed);((x>>11) as f64)/((1u64<<53) as f64)}
 fn bot_lag(id:u32,t:[f64;3],dt:f64)->[f64;3]{static L:std::sync::Mutex<std::collections::BTreeMap<u32,[f64;3]>>=std::sync::Mutex::new(std::collections::BTreeMap::new());let mut m=L.lock().unwrap_or_else(|e|e.into_inner());let o=m.get(&id).copied().unwrap_or(t);let far=((t[0]-o[0]).powi(2)+(t[2]-o[2]).powi(2)).sqrt()>20.;let k=1.-(-dt/0.13).exp();let n=if far{t}else{[o[0]+(t[0]-o[0])*k,o[1]+(t[1]-o[1])*k,o[2]+(t[2]-o[2])*k]};m.insert(id,n);n}
 fn bot_spread(id:u32){let mut g=BRAIN.lock().unwrap_or_else(|e|e.into_inner());if let Some(b)=g.get_mut(&id){b.yaw+=(Self::bot_rn2()-0.5)*3.0;b.pitch+=(Self::bot_rn2()-0.5)*2.4;}}
 fn bot_recoil(id:u32){let mut g=BRAIN.lock().unwrap_or_else(|e|e.into_inner());if let Some(b)=g.get_mut(&id){b.pitch-=1.0+Self::bot_rn2()*0.7;b.yaw+=(Self::bot_rn2()-0.5)*0.8;}}
 fn bot_aim_hit(id:u32,bpos:[f64;3],tpos:[f64;3])->(bool,f64,f64){let b=BRAIN.lock().unwrap_or_else(|e|e.into_inner()).get(&id).copied();let Some(b)=b else{return (false,180.,99.)};let (y,p)=(b.yaw.to_radians(),b.pitch.to_radians());let dir=[y.sin()*p.cos(),-p.sin(),y.cos()*p.cos()];let eye=[bpos[0],bpos[1]+1.55,bpos[2]];let v=[tpos[0]-eye[0],tpos[1]+1.0-eye[1],tpos[2]-eye[2]];let len=(v[0]*v[0]+v[1]*v[1]+v[2]*v[2]).sqrt().max(0.01);let t=(v[0]*dir[0]+v[1]*dir[1]+v[2]*dir[2]).max(0.);let dl=[v[0]-dir[0]*t,v[1]-dir[1]*t,v[2]-dir[2]*t];let miss=(dl[0]*dl[0]+dl[1]*dl[1]+dl[2]*dl[2]).sqrt();let err=(t/len).clamp(-1.,1.).acos().to_degrees();(t>0.&&miss<=0.28/*BOTMISS*/,err,miss)}
 fn bot_aim_ready(id:u32,bpos:[f64;3],tpos:[f64;3],now:f64)->bool{let b=BRAIN.lock().unwrap_or_else(|e|e.into_inner()).get(&id).copied();let Some(b)=b else{return false};let (_,err,_)=Self::bot_aim_hit(id,bpos,tpos);b.los&&now>=b.seen_at+learn_p()[0]&&err<4.}
 fn bots_brain(&mut self,now:f64){
 const G:f64=18.;const RUN:f64=5.5;const WALK:f64=3.5;const CROUCH:f64=3.5;
 let ids:Vec<u32>=self.bots.keys().copied().collect();
 for id in ids{
  let (owner,pos,bhp)={let Some(b)=self.bots.get(&id)else{continue};(b.owner.clone(),b.player.position,b.player.health)};
  if bhp<=0.{continue}
  let Some((tpos,tyaw,tlook))=self.peers.values().find(|q|q.identity.id().eq_ignore_ascii_case(&owner)&&q.initialized&&q.respawn_at.is_none()&&q.player.health>0.).map(|q|(q.player.position,Game::yaw(&q.player),q.player.look))else{continue};
  let mut br=BRAIN.lock().unwrap_or_else(|e|e.into_inner()).get(&id).copied().unwrap_or(Br{yaw:0.,pitch:0.,vy:0.,air:false,jt:0.,strafe:1.,st_until:0.,crouch_until:0.,seen_at:0.,los:false,last:now-0.2,look_sent:0.,cover:None,tp:tpos});
  if now-br.last<0.045{continue}
  let dt=(now-br.last).clamp(0.03,0.25);
  let eye=[pos[0],pos[1]+1.55,pos[2]];let chest=[tpos[0],tpos[1]+1.0,tpos[2]];
  let dx=tpos[0]-pos[0];let dz=tpos[2]-pos[2];let d=dx.hypot(dz).max(0.01);let (ux,uz)=(dx/d,dz/d);
  let los=self.bot_los(eye,chest);
  if los&&!br.los{br.seen_at=now}
  br.los=los;
  let tv=(tpos[0]-br.tp[0]).hypot(tpos[2]-br.tp[2])/dt;br.tp=tpos;
  let aimed=revoked_state::strict_ac::aim(tpos,tyaw,tlook,pos,true,false)!=revoked_state::strict_ac::Aim::Reject;
  let reloading={let m=BOTMAG.lock().unwrap_or_else(|e|e.into_inner());m.get(&id).map(|x|x.1>0.&&now<x.1).unwrap_or(false)};
  /*BOTNOFLEE*/let low=false;let _=bhp;
  let mut state:u8=0;let (mut mx,mut mz,mut sp):(f64,f64,f64)=(0.,0.,0.);
  if low{
   if br.cover.is_none(){
    let mut best:Option<([f64;3],f64)>=None;
    for k in 0..8{let a=(k as f64)*std::f64::consts::FRAC_PI_4;let cx=pos[0]+a.sin()*7.;let cz=pos[2]+a.cos()*7.;
     let Some(h)=self.game.terrain.height(cx,cz)else{continue};let c=[cx,h,cz];
     if self.bot_los(eye,[c[0],c[1]+1.55,c[2]])&&!self.bot_los([c[0],c[1]+1.55,c[2]],chest){let dd=(c[0]-pos[0]).hypot(c[2]-pos[2]);if best.map_or(true,|b|dd<b.1){best=Some((c,dd))}}}
    br.cover=best.map(|b|b.0);
   }
   match br.cover{
    Some(c) if (c[0]-pos[0]).hypot(c[2]-pos[2])>=1.0=>{let cx=c[0]-pos[0];let cz=c[2]-pos[2];let cd=cx.hypot(cz).max(0.01);mx=cx/cd;mz=cz/cd;sp=RUN}
    Some(_)=>{state=3}
    None=>{mx=-ux;mz=-uz;sp=RUN}
   }
  }else if !los{br.cover=None;mx=ux;mz=uz;sp=RUN}
  else{
   br.cover=None;
   if now>=br.st_until{br.strafe=if Self::bot_rnd(id,now,1)<0.5{1.}else{-1.};br.st_until=now+(0.5+Self::bot_rnd(id,now,2)*1.3)*learn_p()[4];}
   /*BOTRUN*/if d>6.{mx=ux;mz=uz;sp=RUN}else if d<3.{mx=-uz*br.strafe;mz=ux*br.strafe;sp=WALK}else{mx=-uz*br.strafe+ux*0.35;mz=ux*br.strafe+uz*0.35;sp=WALK}
   if now<br.crouch_until{state=3;sp=sp.min(CROUCH)}
   else if d>14.&&!aimed&&!br.air&&Self::bot_rnd(id,now,3)<0.03{br.crouch_until=now+1.2+Self::bot_rnd(id,now,4)*1.3}
  }
  if !br.air&&now>=br.jt&&((aimed&&Self::bot_rnd(id,now,5)<learn_p()[3])||Self::bot_rnd(id,now,6)<0.01){br.air=true;br.vy=5.66;br.jt=now+1.2+Self::bot_rnd(id,now,7)*1.5;br.crouch_until=0.}
  let step=sp*dt;let (mut nx,mut nz)=(pos[0]+mx*step,pos[2]+mz*step);
  /*BOTWALL*/if sp>0.{let (fx,fz)=(nx+mx*0.7,nz+mz*0.7);let hit=[0.4,1.2].iter().any(|h|!self.bot_los([pos[0],pos[1]+h,pos[2]],[fx,pos[1]+h,fz]));if hit{nx=pos[0];nz=pos[2];br.strafe=-br.strafe;br.cover=None}}/*BOTCOLL*/if sp>0.{/*BOTCOLL2*/static BE:std::sync::Mutex<std::collections::BTreeMap<u32,revoked_state::native_collision::Entries>>=std::sync::Mutex::new(std::collections::BTreeMap::new());let mut bg=BE.lock().unwrap();let ne=bg.entry(id as u32).or_default();/*BOTH3*/let mut blk=|a:[f64;3],b:[f64;3]|{if self.game.scene.blocks_move(a,b){return true;}let mut r=false;for dy in [0.0f64,0.5,1.0]{let a2=[a[0],a[1]+dy,a[2]];let b2=[b[0],b[1]+dy,b[2]];if self.game.buildings.movement_blocked(&self.game.world,&self.game.geometry,&mut *ne,a2,b2,now){r=true;}}r};let gy=|x:f64,z:f64|self.game.terrain.height(x,z).unwrap_or(pos[1]);let p0=pos;let full=[nx,gy(nx,nz),nz];if blk(p0,full){let xo=[nx,gy(nx,pos[2]),pos[2]];let zo=[pos[0],gy(pos[0],nz),nz];if !blk(p0,xo){nz=pos[2]}else if !blk(p0,zo){nx=pos[0]}else{nx=pos[0];nz=pos[2];br.strafe=-br.strafe;br.cover=None}}}
  let ground=self.game.terrain.height(nx,nz).unwrap_or(pos[1]);let mut y=ground;
  if br.air{br.vy-=G*dt;y=pos[1]+br.vy*dt;if y<=ground&&br.vy<0.{y=ground;br.air=false;br.vy=0.}else{state=if br.vy>0.{4}else{0}}}
  if y<ground{y=ground}
  let ey=pos[1]+1.55;
  /*BOTAIM*/let lg=Self::bot_lag(id,chest,dt);let ldx=lg[0]-pos[0];let ldz=lg[2]-pos[2];let ld=ldx.hypot(ldz).max(0.01);let want_yaw=if sp>WALK+0.1{mx.atan2(mz).to_degrees()}else if los{ldx.atan2(ldz).to_degrees()}else if sp>0.{mx.atan2(mz).to_degrees()}else{br.yaw};
  let want_pitch=if los{-((lg[1]-ey).atan2(ld)).to_degrees()}else{0.};
  let wob=|k:f64|(now*k+id as f64).sin();
  let amp=(0.7+0.35*tv.min(8.)+if sp>0.{0.9}else{0.}+d*0.025)*learn_p()[2];
  let wy=want_yaw+amp*(wob(3.1)+0.5*wob(7.3));let wp=want_pitch+0.6*amp*(wob(2.3)+0.5*wob(5.9));
  let lpp=learn_p();let rate=if los&&now<br.seen_at+lpp[0]{40.}else{lpp[1]};let lim=rate*dt;
  let dyaw=((wy-br.yaw+180.).rem_euclid(360.)-180.).clamp(-lim,lim);br.yaw=(br.yaw+dyaw).rem_euclid(360.);
  br.pitch+=(wp-br.pitch).clamp(-lim,lim);
  if let Some(b)=self.bots.get_mut(&id){b.player.position=[nx,y,nz];b.player.look=br.pitch as f32;}
  let vy=if br.air{br.vy}else{0.};
  let m=revoked_state::session::Move{state,position:[nx,y,nz],direction:{let (syw,cyw)=br.yaw.to_radians().sin_cos();[mx*cyw-mz*syw,0.,mx*syw+mz*cyw]},velocity:[mx*sp,vy,mz*sp],yaw:br.yaw};/*BOTLOCAL*/
  if let Ok(pkt)=self.wire.moved(id,&m){for q in self.peers.values().filter(|q|q.initialized){let _=q.out.send(vec![pkt.clone()],now);}}
  if now-br.look_sent>0.2{br.look_sent=now;if let Ok(msg)=self.wire.rpc(id,"Oxide.PlayerManager$$RpcSetLookAngle",&[wire::Value::Float(br.pitch as f32)]){for q in self.peers.values().filter(|q|q.initialized){let _=q.out.send(vec![msg.clone()],now);}}}
  br.last=now;
  BRAIN.lock().unwrap_or_else(|e|e.into_inner()).insert(id,br);
 }
 }
 fn bot_shoot(&mut self,bid:u32,target:u32,dmg:f32,now:f64)->io::Result<()>{
 let Some(b)=self.bots.get(&bid)else{return Ok(())};
 let bpos=b.player.position;let bname=format!("TESTBOT-{}",bid);
 let weapon=b.player.slots.get(&(24+b.player.selected.max(0) as u8)).map(|i|i.name.as_str().to_string()).unwrap_or_else(||"unknown".to_string());
 /*BOTARMOR*/let raw=dmg;
 let (dead,death)={
  let Some(q)=self.peers.get_mut(&target)else{return Ok(())};
  let Some(dmg)=revoked_state::pvp::damage(&self.game,&self.zones,&self.bots[&bid].player,&q.player,revoked_state::pvp::Attack{damage:raw,cooldown:1.1,ranged:true})else{return Ok(())};if q.player.health<=0.||!dmg.is_finite()||dmg<=0.{return Ok(())}
  let distance=bpos.iter().zip(q.player.position).map(|(a,b)|(a-b).powi(2)).sum::<f64>().sqrt() as f32;
  q.player.health=(q.player.health-dmg).max(0.);
  let dead=q.player.health<=0.;
  eprintln!("BOTSHOT bot={} -> {} dmg={:.1} hp={:.1}",bid,target,dmg,q.player.health);
  let _=q.out.send(vec![self.wire.health(&q.player)?],now);
  let _=q.out.send(vec![self.wire.rpc(bid,"Oxide.PlayerManager$$RpcOnHit",&[wire::Value::Bool(false)])?],now);
  let mut death=Vec::new();
  if dead{q.player.open_box=None;q.pending_move=None;q.pending_aim=None;q.bag_notice_at=Some(now+1.2);death=self.wire.player_death(&q.player,&bname,&weapon,distance,-1)?;let _=q.out.send(death.clone(),now);
   if let Err(e)=self.saves.capture(q.identity.id(),&q.player,now){eprintln!("PLAYER SAVE id={target}: {e}");}}
  (dead,death)
 };
 if dead{for peer in self.peers.values().filter(|x|x.initialized&&x.player.id!=target&&x.remote_players.contains(&target)){let _=peer.out.send(death.clone(),now);}}
 Ok(())
 }
 fn bot_broadcast(&self,p:&Peer,msgs:Vec<Vec<u8>>,now:f64){for q in std::iter::once(p).chain(self.peers.values()){let _=q.out.send(msgs.clone(),now);}}
 fn sync_clock(&self,current:Option<&Peer>,now:f64){for q in current.into_iter().chain(self.peers.values()).filter(|q|q.initialized){if let Ok(msg)=self.wire.game_time(q.player.id,self.clock.hour(now)){let _=q.out.send(vec![msg],now);}}}
 fn announce(&self,p:&Peer,msg:&str,now:f64){for q in std::iter::once(p).chain(self.peers.values()).filter(|q|q.initialized){if let Ok(packet)=self.wire.server_chat(q.player.id,msg){let _=q.out.send(vec![packet],now);}}}
 fn punish_cmd(&mut self,p:&Peer,parts:&[&str],now:f64)->io::Result<String>{
  let stamp=unix()?;let cmd=parts[0];if cmd=="banlist"{let rows=self.moderation.bans.iter().filter(|(_,b)|b.active(stamp)).map(|(a,b)|format!("{} ({}) [{}] {}",b.name,a,b.span(stamp),b.reason)).collect::<Vec<_>>();return Ok(if rows.is_empty(){"Баны: нет".into()}else{format!("Баны: {}",rows.join("; "))});}
  let who=*parts.get(1).ok_or_else(||error("Укажи игрока или PlayFab ID"))?;let target=self.find_peer(who);let (account,name)=if let Some(id)=target{let q=&self.peers[&id];(q.identity.id().to_ascii_uppercase(),q.identity.name().to_string())}else{let account=moderation::account(who).ok_or_else(||error("Игрок не найден; укажи точный PlayFab ID"))?;(account.clone(),account)};
  if matches!(cmd,"unban"|"unmute"){let map=if cmd=="unban"{&mut self.moderation.bans}else{&mut self.moderation.mutes};if map.remove(&account).is_none(){return Err(error("Наказание не найдено"));}self.capture_extra(now);self.announce(p,&format!("{} снял {} с {}",p.identity.name(),if cmd=="unban"{"бан"}else{"мут"},name),now);return Ok("Наказание снято".into());}
  if self.is_admin(&account)||account.eq_ignore_ascii_case(p.identity.id()){return Err(error("DEV нельзя наказать"));}
  if cmd=="kick"&&target.is_none(){return Err(error("Игрок не найден"));}
  let (expires,reason)=if cmd=="kick"{(None,parts[2..].join(" "))}else{let token=parts.get(2).ok_or_else(||error("Укажи срок: 30s, 15m, 2h, 7d или perm"))?;(moderation::duration(token,stamp)?,parts[3..].join(" "))};
  let reason:String=if reason.trim().is_empty(){if cmd=="mute"{"нарушение правил чата".into()}else{"решение администратора".into()}}else{network_wire::chat_text(&reason).chars().take(160).collect()};
  let record=Punishment{reason:reason.clone(),expires,by:p.identity.id().to_ascii_uppercase(),name:name.clone()};let span=if cmd=="kick"{String::new()}else{format!(" ({})",record.span(stamp))};
  if cmd=="ban"{self.moderation.bans.insert(account.clone(),record);}else if cmd=="mute"{self.moderation.mutes.insert(account.clone(),record);}self.capture_extra(now);
  let action=match cmd{"ban"=>"забанил","mute"=>"выдал мут","kick"=>"кикнул",_=>unreachable!()};let msg=format!("{} {action} {name}{span}. Причина: {reason}",p.identity.name());self.announce(p,&msg,now);
  eprintln!("MODERATION kind={cmd} actor={} target={} expires={expires:?} reason={reason}",p.identity.id(),account);
  if matches!(cmd,"kick"|"ban"){if let Some(id)=target{let q=self.peers.get_mut(&id).unwrap();let packet=self.wire.rpc(id,"Oxide.PlayerManager$$TargetKick",&[wire::Value::String(Some(network_wire::server_notice(&format!("{reason}{span}"))))])?;let _=q.out.send(vec![packet],now);q.kick_at=Some(now+0.4);}}
  Ok(format!("{}: {}",if cmd=="ban"{"Бан"}else if cmd=="mute"{"Мут"}else{"Кик"},name))
 }
 fn team_cmd(&mut self,p:&Peer,args:&[&str],now:f64)->io::Result<String>{let acc=p.identity.id().to_ascii_uppercase();match args{
  ["create"|"создать",rest @ ..] if !rest.is_empty()=>self.teams.create(&acc,p.identity.name(),&rest.join(" "))?,
  ["invite"|"пригласить",who]=>{let id=self.find_peer(who).ok_or_else(||error("Игрок не найден"))?;let q=&self.peers[&id];let name=self.teams.invite(&acc,&q.identity.id().to_ascii_uppercase(),now)?;q.out.send(vec![self.wire.rpc(id,"Oxide.PlayerTeam$$RpcSendTeamInvite",&[wire::Value::String(Some(name))])?,self.wire.server_chat(id,"Вас пригласили в команду: /team accept или /team decline")?],now)?;return Ok("Приглашение отправлено".into());},
  ["accept"|"принять"]=>self.teams.answer(&acc,p.identity.name(),true,now)?,["decline"|"отклонить"]=>self.teams.answer(&acc,p.identity.name(),false,now)?,["leave"|"выйти"]=>self.teams.leave(&acc)?,
  ["kick"|"выгнать",who]=>{let t=self.teams.get(&acc).ok_or_else(||error("Нет команды"))?;let mut m=t.members.iter().filter(|(a,n)|a.eq_ignore_ascii_case(who)||n.eq_ignore_ascii_case(who));let target=m.next().ok_or_else(||error("Игрок не найден"))?.0.clone();if m.next().is_some(){return Err(error("Укажи точный ID"));}self.teams.kick(&acc,&target)?;},
  ["list"|"список"|"info"]=>{let t=self.teams.get(&acc).ok_or_else(||error("Вы не состоите в команде"))?;return Ok(format!("Команда {}: {}",t.name,t.members.values().cloned().collect::<Vec<_>>().join(", ")));},
  _=>return Ok("/team create <имя> | invite <игрок> | accept | decline | leave | kick <игрок> | list".into())};self.capture_extra(now);self.push_teams(p,now)?;Ok("Команда обновлена".into())}
 fn vehicle_motion(&mut self,who:u32,mut m:revoked_state::vehicle::Motion,now:f64)->io::Result<()> {
  let Some(p)=self.peers.get(&who)else{return Ok(());};if !p.initialized||p.player.health<=0.||p.mounted!=Some(m.id)||!p.replicas.contains(m.id){return Ok(());}let Some(e)=self.game.world.get(m.id)else{return Ok(());};if (e.kind.as_ref()=="copter")!=m.heli||!self.game.special.parked(m.id){return Ok(());}let old=e.position;let pos=m.position();let dist=old.iter().zip(pos).map(|(a,b)|(a-b).powi(2)).sum::<f64>().sqrt();let terrain=self.game.terrain.height(pos[0],pos[2]);let sweep=(1..=(dist.min(60.)/0.75).ceil().max(1.) as usize).any(|i|{let n=(dist.min(60.)/0.75).ceil().max(1.);let t=i as f64/n;let x=old[0]+(pos[0]-old[0])*t;let y=old[1]+(pos[1]-old[1])*t;let z=old[2]+(pos[2]-old[2])*t;self.game.terrain.height(x,z).is_none_or(|h|y<h-0.2)});let probe=[pos[0],old[1],pos[2]];let floor=self.game.physics_floor(probe).map(|h|h+if m.heli{0.18}else{0.05});let floor_cross=pos[1]<old[1]&&floor.is_some_and(|h|old[1]>=h-0.12&&pos[1]<h-0.12);let bad=dist>60.||sweep||floor_cross||terrain.is_none_or(|h|pos[1]<h-0.2)||self.game.vehicle_crosses(old,pos,m.heli)||m.rotation().is_none();if bad{let a=e.yaw.to_radians()/2.;let q=e.rot.unwrap_or([0.,a.sin(),0.,a.cos()]);for (dst,src) in m.values.iter_mut().zip(old.into_iter().chain(q)){*dst=src as f32;}m.values[7..].fill(0.);return p.out.send(vec![m.packet()],now);}let q=m.rotation().unwrap();self.vehicle_rpcs.insert(m.id,m.rpc);self.game.world.relocate(m.id,pos)?;self.game.world.orient(m.id,q)?;let yaw=self.game.world.get(m.id).unwrap().yaw;let p=self.peers.get_mut(&who).unwrap();p.player.position=pos;let msg=m.packet();let mv=session::Move{state:0,position:pos,direction:[0.;3],velocity:[0.;3],yaw};let driver=self.wire.moved(who,&mv)?;for (&id,q) in &self.peers{if id!=who&&q.initialized&&q.replicas.contains(m.id){let mut batch=vec![msg.clone()];if q.remote_players.contains(&who){batch.push(driver.clone());}let _=q.out.send(batch,now);}}Ok(())}
 fn lucky_tick(&mut self,now:f64){
  struct R{phase:u8,until:f64,win:usize,bets:Vec<(u32,usize,u32)>,say:f64}
  static L:std::sync::Mutex<R>=std::sync::Mutex::new(R{phase:0,until:0.,win:0,bets:Vec::new(),say:0.});
  const NUMS:[u32;5]=[1,3,5,10,20];
  const W:[u32;5]=[24,15,7,4,2];
  const BET:f64=30.;const SPIN:f64=14.;const PAY:f64=12.;
  const STAKE_BACK:bool=true;
  const COMP:u8=0;
  const SEND_INDEX:bool=false;
  let terms:Vec<u32>=self.game.special.boxes.iter().filter(|(_,b)|b.panel=="terminal").map(|(&id,_)|id).collect();
  if terms.is_empty(){return;}
  let mut st=L.lock().unwrap_or_else(|e|e.into_inner());{*LUCKY_T.lock().unwrap_or_else(|e|e.into_inner())=(st.until,st.phase as i32);}
  let mut lock:Option<(bool,i64)>=None;let mut next:Option<f32>=None;let mut sound=false;
  if st.phase==0||(now>=st.until&&st.phase==3){
   st.phase=1;st.until=now+BET;st.say=now;lock=Some((false,0));next=Some(BET as f32);
  }else if now>=st.until{
   if st.phase==1{
    let mut bets=Vec::new();
    for &id in &terms{if let Some(b)=self.game.special.boxes.get(&id){for k in 0..5u8{if let Some(it)=b.slots.get(&k).filter(|i|i.name=="scrap"){bets.push((id,k as usize,it.amount));}}}}
    let mut r=self.game.special.randint(0,51);let mut win=0usize;
    for (i,w) in W.iter().enumerate(){if r<*w{win=i;break;}r-=*w;}
    eprintln!("LUCKY SPIN win={} bets={} {:?}",NUMS[win],bets.len(),bets.iter().map(|b|(b.1,b.2)).collect::<Vec<_>>());
    let shown=if SEND_INDEX{win as i64}else{NUMS[win] as i64};
    lock=Some((true,shown));
    st.bets=bets;st.win=win;st.phase=2;st.until=now+SPIN;{let mut w=WHEEL.lock().unwrap_or_else(|e|e.into_inner());let tgt=((w[4]/360.).floor()+WHEEL_TURNS)*360.+wheel_seg(NUMS[win],now);w[0]=now;w[1]=w[4];w[2]=tgt;w[3]=1.;}
   }else if st.phase==2{
    let win=st.win;let bets=std::mem::take(&mut st.bets);
    let mut paid=0u32;let mut touched:Vec<u32>=Vec::new();
    for (id,k,amt) in bets{
     let key=k as u8;
     let cur=self.game.special.boxes.get(&id).and_then(|b|b.slots.get(&key)).filter(|i|i.name=="scrap").map(|i|i.amount).unwrap_or(0);
     let stake=cur.min(amt);if stake==0{continue;}
     let add=if k==win{stake*NUMS[k]+if STAKE_BACK{stake}else{0}}else{0};
     let new=(cur-stake).min(1000);
     let item=self.game.catalog.item("scrap",new,-1);
     if let Some(b)=self.game.special.boxes.get_mut(&id){
      if add>0{let w=b.slots.get(&WIN_SLOT).filter(|i|i.name=="scrap").map(|i|i.amount).unwrap_or(0)+add;if let Some(wi)=self.game.catalog.item("scrap",w.min(1000),-1){b.slots.insert(WIN_SLOT,wi);}}if new==0{b.slots.remove(&key);}else if let Some(it)=item{b.slots.insert(key,it);}
     }
     paid+=add;if !touched.contains(&id){touched.push(id);}
    }
    for id in touched{let _=self.box_update(None,id,now);}
    eprintln!("LUCKY PAYOUT win={} paid={}",NUMS[win],paid);
    sound=paid>0;lock=Some((false,0));next=Some((PAY+BET) as f32);
    st.phase=3;st.until=now+PAY;
   }
  }else if (st.phase==1||st.phase==3)&&LUCKY_OPENED.swap(false,std::sync::atomic::Ordering::Relaxed){
   st.say=now;next=Some((st.until-now).max(0.) as f32+if st.phase==3{BET as f32}else{0.});
  }
  {let mut w=WHEEL.lock().unwrap_or_else(|e|e.into_inner());if w[3]>0.{let t=((now-w[0])/SPIN).clamp(0.,1.);let e=1.-(1.-t).powi(3);let a=w[1]+(w[2]-w[1])*e;if (a-w[4]).abs()>0.3||t>=1.{w[4]=a;if t>=1.{w[3]=0.;}if let Ok(m)=self.wire.lucky_angle(WHEEL_ID,a as f32){for q in self.peers.values().filter(|q|q.initialized){let _=q.out.send(vec![m.clone()],now);}}}}}drop(st);
  let mut msgs:Vec<(u32,Vec<u8>)>=Vec::new();
  for &id in &terms{
   if let Some((l,n))=lock{if let Ok(m)=self.wire.lucky_lock(id,COMP,l,n){msgs.push((id,m));}}
   if let Some(s)=next{if let Ok(m)=self.wire.lucky_next(id,COMP,s){msgs.push((id,m));}}
   if sound{if let Ok(m)=self.wire.lucky_win(id,COMP){msgs.push((id,m));}}
  }
  for (id,m) in msgs{
   for q in self.peers.values().filter(|q|q.initialized&&q.player.open_box==Some(id)){let _=q.out.send(vec![m.clone()],now);}
  }
 }
 fn lucky_open(&mut self,p:&mut Peer,id:u32,now:f64)->io::Result<()> {
  if !LUCKY_SEATED.lock().unwrap_or_else(|e|e.into_inner()).contains(&p.player.id){return Ok(());}eprintln!("LUCKY OPEN player={} id={}",p.player.id,id);
  self.game.special.ensure_lucky(id);
  let b=&self.game.special.boxes[&id];
  let msg=self.wire.loot_panel(p.player.id,id,b,&self.game.catalog)?;
  p.out.send(vec![msg],now)?;
  p.player.open_box=Some(id);{let (u,ph)=*LUCKY_T.lock().unwrap_or_else(|e|e.into_inner());if ph==1||ph==3{let s=((u-now).max(0.) as f32)+if ph==3{30.}else{0.};if let Ok(m)=self.wire.lucky_next(id,0u8,s){p.out.send(vec![m],now)?;}}}
  Ok(())
 }
 fn lucky_seat(&mut self,p:&mut Peer,sid:u32,now:f64)->io::Result<()> {
  eprintln!("SEAT CLICK player={} seat={}",p.player.id,sid);LUCKY_SEATED.lock().unwrap_or_else(|e|e.into_inner()).insert(p.player.id);
  if p.mounted.is_some(){return Ok(());}
  p.out.send(vec![self.wire.rpc(p.player.id,"Oxide.PlayerInteraction$$RpcMountSeat",&[wire::Value::U(sid.into())])?],now)
 }
 fn mount(&mut self,p:&mut Peer,id:u32,now:f64)->io::Result<()> {
  if p.mounted.is_some()||!p.replicas.contains(id)||!self.game.special.parked(id)||!self.game.special.owner(id,&p.identity.id().to_ascii_uppercase())||!self.game.special.accessible(&self.game.world,id,p.player.position)||self.peers.values().any(|q|q.mounted==Some(id)){return Ok(());}
  let pos=self.game.world.get(id).ok_or_else(||error("parked object missing"))?.position;
  let packets=self.wire.seat_transition(&p.player,id,true)?;
  self.game.teleport(&mut p.player,pos,now)?;p.pending_move=None;self.vehicle_falls.remove(&id);p.mounted=Some(id);
  p.out.send(packets.owner,now)?;p.seat_viewers.clear();
  for q in self.peers.values().filter(|q|q.initialized&&!q.invisible&&q.respawn_at.is_none()&&q.replicas.contains(id)&&q.remote_players.contains(&p.player.id)&&relay_near(q.player.position,pos)){
   if q.out.send(packets.observer.clone(),now).is_ok(){p.seat_viewers.insert(q.player.id);}
  }
  eprintln!("NET vehicle enter: player={}; vehicle={id}; owner_rpc=11672,41144; observer_state_only={}; uptime={now:.3}",p.player.id,p.seat_viewers.len());Ok(())
 }
 fn exit_seat(&mut self,p:&mut Peer,now:f64)->io::Result<()> {
  let Some(id)=p.mounted.take()else{LUCKY_SEATED.lock().unwrap_or_else(|e|e.into_inner()).remove(&p.player.id);let up=p.player.position.map(|x|x as f32).to_vec();p.out.send(vec![self.wire.rpc(p.player.id,"Oxide.PlayerManager$$RpcDismountSeat",&[wire::Value::Floats(up),wire::Value::Floats(vec![0.;3])])?],now)?;return Ok(());};let pos=self.game.world.get(id).map(|e|e.position).unwrap_or(p.player.position);
  self.vehicle_falls.insert(id,0.);self.game.teleport(&mut p.player,[pos[0],pos[1]+1.,pos[2]],now)?;
  let packets=self.wire.seat_transition(&p.player,id,false)?;let viewers=std::mem::take(&mut p.seat_viewers);let mut sent=0;
  p.out.send(packets.owner,now)?;
  for q in self.peers.values().filter(|q|q.initialized&&q.respawn_at.is_none()&&viewers.contains(&q.player.id)){
   if q.out.send(packets.observer.clone(),now).is_ok(){sent+=1;}
  }
  eprintln!("NET vehicle exit: player={}; vehicle={id}; owner_rpc=57257; observer_state_only={sent}; uptime={now:.3}",p.player.id);Ok(())
 }
 fn damage_world_object(&mut self,current:Option<&Peer>,target:u32,damage:f64,now:f64)->io::Result<bool>{
  let Some(e)=self.game.world.get(target)else{return Ok(false);};if e.health<=0.||e.animal_dead||self.zones.safe(e.position){return Ok(false);}let kind=e.kind.clone();
  let dead=match kind.as_ref(){"animal"=>self.game.animal_damage(target,damage,now)?,"barrel"=>self.game.barrel_damage(target,damage,now)?,"piece"=>self.game.buildings.damage_piece(&mut self.game.world,target,damage)?,_ if self.game.special.owned_deployable(target)=>{let dmg=if current.is_some()&&matches!(kind.as_ref(),"storage_box"|"storage_box_large"|"furnace"){damage.min(20.)}else{damage};self.game.special.damage_deployable(&mut self.game.world,target,dmg,now)?},_=>return Ok(false)};
  if !matches!(kind.as_ref(),"animal"|"barrel"){if dead{self.structure_hit_at.remove(&target);}else{self.structure_hit_at.insert(target,now);}}let mut packets=Vec::new();if let Some(e)=self.game.world.get(target){packets=match kind.as_ref(){"animal"=>if dead{vec![self.wire.animal_anim(e,false)?,self.wire.animal_death(e)?]}else{vec![self.wire.animal_health(e)?]},"barrel"=>self.wire.barrel_state(e)?,"piece"=>vec![self.wire.piece_health(e)?],_=>self.wire.piece_health(e).into_iter().collect()};}
  for q in current.into_iter().chain(self.peers.values()).filter(|q|q.initialized&&q.replicas.contains(target)){let _=q.out.send(packets.clone(),now);}if kind.as_ref()=="piece"||!matches!(kind.as_ref(),"animal"|"barrel"){self.capture_extra(now);}Ok(true)
 }
 /*TURRET1*/fn tick_turrets(&mut self,now:f64){
  use std::cell::RefCell;use std::collections::HashMap;
  thread_local!{static TUR:RefCell<(f64,f64,HashMap<u32,f64>,u64)>=RefCell::new((0.,0.,HashMap::new(),0x9E37_79B9_7F4A_7C15));}
  let (go,snow_sync)=TUR.with(|t|{let mut t=t.borrow_mut();if now<t.0{return (false,false);}t.0=now+0.1;let s=now>=t.1;if s{t.1=now+3.;}(true,s)});
  if !go{return;}
  let dist=|a:[f64;3],b:[f64;3]|->f64{a.iter().zip(b).map(|(x,y)|(x-y).powi(2)).sum::<f64>().sqrt()};
  let units:Vec<(u32,&'static str,[f64;3],f64,bool)>=self.game.special.boxes.iter().filter(|(_,b)|matches!(b.panel,"turret"|"guntrap"|"snowmachine")).filter_map(|(&id,b)|{let e=self.game.world.get(id)?;(e.health>0.).then_some((id,b.panel,e.position,e.yaw,b.running))}).collect();
  for (id,panel,pos,yaw,running) in units{
   if panel=="snowmachine"{if snow_sync&&running{if let Some(e)=self.game.world.get(id){if let Ok(m)=self.wire.snow_status(e,2){for q in self.peers.values().filter(|q|q.initialized&&q.replicas.contains(id)){let _=q.out.send(vec![m.clone()],now);}}}}continue;}
   if !TUR.with(|t|t.borrow().2.get(&id).map_or(true,|&n|now>=n)){continue;}
   if self.zones.safe(pos){continue;}
   let turret=panel=="turret";let ammo=if turret{"556.bullet"}else{"shell"};
   let Some(slot)=self.game.special.boxes.get(&id).and_then(|b|b.slots.iter().find(|(_,it)|it.name==ammo&&it.amount>0).map(|(&i,_)|i))else{if turret/*TUR2*/{if let Some(e)=self.game.world.get(id){let mut v=0f32.to_le_bytes().to_vec();v.extend(1f32.to_le_bytes());v.extend(0f32.to_le_bytes());if let Ok(m)=self.wire.comp_rpc_both(e,"AutoTurret","System.Void Oxide.AutoTurret::RpcAimDirection(UnityEngine.Vector3)",&v){for q in self.peers.values().filter(|q|q.initialized&&q.replicas.contains(id)){let _=q.out.send(m.clone(),now);}}}}continue;};
   let eye=[pos[0],pos[1]+if turret{1.2}else{0.6},pos[2]];let range=if turret{30.}else{5.};
   let (fx,fz)=(yaw.to_radians().sin(),yaw.to_radians().cos());let cone=if turret{0.}else{0.6};
   let mut best:Option<(u32,f64,[f64;3])>=None;
   for (&pid,q) in &self.peers{
    if !q.initialized||q.player.health<=0.||q.respawn_at.is_some()||q.kick_at.is_some()||q.invisible||q.mounted.is_some()||(q.god&&self.can_cmd(q,"god"))||self.zones.safe(q.player.position){continue;}
    let acc=q.identity.id().to_ascii_uppercase();
    if self.game.special.owner(id,&acc)||self.game.special.boxes.iter().any(|(&cid,b)|b.panel=="cupboard"&&b.auth.contains(&acc)&&self.game.world.get(cid).is_some_and(|c|dist(c.position,pos)<30.)){continue;}
    let mut t=q.player.position;t[1]+=1.1;let d=dist(eye,t);if !d.is_finite()||d>range{continue;}
    let (dx,dz)=(t[0]-pos[0],t[2]-pos[2]);let h=dx.hypot(dz);if h>0.5&&(dx*fx+dz*fz)/h<cone{continue;}
    if self.game.scene.blocks_ray(eye,t)||self.game.buildings.blocked_except(&self.game.world,eye,t,Some(id)){continue;}
    if best.as_ref().map_or(true,|b|d<b.1){best=Some((pid,d,t));}
   }
   let Some((pid,d,t))=best else{if turret/*TUR2*/{if let Some(e)=self.game.world.get(id){let a=(yaw+50.*(now*0.7).sin()).to_radians();let mut v=(a.sin() as f32).to_le_bytes().to_vec();v.extend(0f32.to_le_bytes());v.extend((a.cos() as f32).to_le_bytes());if let Ok(m)=self.wire.comp_rpc_both(e,"AutoTurret","System.Void Oxide.AutoTurret::RpcAimDirection(UnityEngine.Vector3)",&v){for q in self.peers.values().filter(|q|q.initialized&&q.replicas.contains(id)){let _=q.out.send(m.clone(),now);}}}}continue;};
   TUR.with(|x|{x.borrow_mut().2.insert(id,now+if turret{0.2}else{1.2});});
   if let Some(b)=self.game.special.boxes.get_mut(&id){let gone=if let Some(it)=b.slots.get_mut(&slot){it.amount-=1;it.amount==0}else{false};if gone{b.slots.remove(&slot);}}
   if let Some(b)=self.game.special.boxes.get(&id){for q in self.peers.values().filter(|q|q.initialized&&q.player.open_box==Some(id)){if let Ok(m)=self.wire.loot_slot(q.player.id,b,slot){let _=q.out.send(vec![m],now);}}}
   let mut fxm:Vec<Vec<u8>>=Vec::new();
   if let Some(e)=self.game.world.get(id){let dn=d.max(0.01);let v3=|v:[f64;3]|->Vec<u8>{v.iter().flat_map(|x|((*x/dn) as f32).to_le_bytes()).collect()};
    if turret{if let Ok(m)=self.wire.comp_rpc_both(e,"AutoTurret","System.Void Oxide.AutoTurret::RpcAimDirection(UnityEngine.Vector3)",&v3([t[0]-eye[0],t[1]-eye[1],t[2]-eye[2]])){fxm.extend(m);}}
    let sig=if turret{"System.Void Oxide.AutoTurret::RpcShotEffects()"}else{"System.Void Oxide.GunTrap::RpcShotEffects()"};
    if let Ok(m)=self.wire.comp_rpc_both(e,if turret{"AutoTurret"}else{"GunTrap"},sig,&[]){fxm.extend(m);}}
   if !fxm.is_empty(){for q in self.peers.values().filter(|q|q.initialized&&q.replicas.contains(id)){let _=q.out.send(fxm.clone(),now);}}
   let raw:f32=TUR.with(|x|{let mut x=x.borrow_mut();let mut roll=||{x.3^=x.3<<13;x.3^=x.3>>7;x.3^=x.3<<17;(x.3>>11) as f64/(1u64<<53) as f64};if turret{if roll()<(1.-d/60.).clamp(0.5,0.95){12.}else{0.}}else{let mut n=0u32;for _ in 0..6{if roll()<(1.-d/5.).max(0.2){n+=1;}}n as f32*9.}});
   if raw<=0.{continue;}
   let Some(q)=self.peers.get_mut(&pid)else{continue;};if q.player.health<=0.{continue;}
   let armor=revoked_state::pvp::protection(&q.player).0 as f32;let dmg=raw*(1.-armor.clamp(0.,85.)/100.);
   q.player.health=(q.player.health-dmg).max(0.);
   if let Ok(m)=self.wire.health(&q.player){let _=q.out.send(vec![m],now);}
   let death=if q.player.health<=0.{q.player.open_box=None;q.pending_move=None;q.pending_aim=None;q.bag_notice_at=Some(now+1.2);eprintln!("TURRET KILL turret={id} kind={panel} target={pid}");self.wire.player_death(&q.player,if turret{"Turret"}else{"Guntrap"},if turret{"turret"}else{"guntrap"},d as f32,0).ok()}else{None};
   if let Some(ref msgs)=death{let _=q.out.send(msgs.clone(),now);}
   if let Err(e)=self.saves.capture(q.identity.id(),&q.player,now){eprintln!("TURRET SAVE target={pid} reason={e}");}
   if let Some(msgs)=death{for peer in self.peers.values().filter(|x|x.initialized&&x.player.id!=pid&&x.remote_players.contains(&pid)){let _=peer.out.send(msgs.clone(),now);}}
  }
 }
 fn tick_world_rockets(&mut self,now:f64){
  let mut charges=Vec::new();self.world_charges.retain(|r|{if now>=r.0{charges.push((r.1,r.2));false}else{true}});
  for (id,target) in charges{if let Some(e)=self.game.world.remove(id){let own=BOOMS.with(|c|{let mut m=c.borrow_mut();m.1.push(e.position);m.0.remove(&id)});self.world_rockets.push((now,e.position,target,own));}}
  let mut due=Vec::new();self.world_rockets.retain(|r|{if now>=r.0{due.push(r.clone());false}else{true}});
  for (_,pos,direct,owner) in due{/*BOOMORIG*/let bmax:f64=if BOOMS.with(|c|{let mut m=c.borrow_mut();if let Some(i)=m.1.iter().position(|q|*q==pos){m.1.swap_remove(i);true}else{false}}){500.}else{250.};eprintln!("BOOMORIG max={} pos={:?}",bmax,pos);let bdmg=|d:f64|->f64{if d<=1.{bmax}else{(bmax*(1.-(d-1.)/9.)).max(0.)}};let boom:f64=if bmax>300.{2.}else{1.};if self.zones.safe(pos){continue;}let ids:Vec<_>=self.game.world.iter().filter(|e|e.health>0.&&!e.animal_dead&&(matches!(e.kind.as_ref(),"animal"|"barrel"|"piece")||self.game.special.owned_deployable(e.id))).filter_map(|e|{if e.kind.as_ref()=="piece"{return self.game.structure_splash(e.id,pos,direct).map(|dmg|(e.id,dmg));}let d=e.position.iter().zip(pos).map(|(a,b)|(a-b).powi(2)).sum::<f64>().sqrt();if Some(e.id)==direct{return Some((e.id,bmax));}if d>=10.{return None;}let mut end=e.position;end[1]+=1.;if self.game.scene.blocks_ray(pos,end)||self.game.buildings.blast_blocked(&self.game.world,pos,end,Some(e.id)){return None;}Some((e.id,bdmg(d)))}).collect();
   if let Some((attacker,name))=owner.as_ref(){
    let hits:Vec<_>=self.peers.iter().filter_map(|(&id,q)|{
     if !q.initialized||q.player.health<=0.||q.respawn_at.is_some()||q.kick_at.is_some()||q.invisible||(q.god&&self.can_cmd(q,"god"))||self.zones.safe(q.player.position){return None;}
     let mut end=q.player.position;end[1]+=1.;let d=end.iter().zip(pos).map(|(a,b)|(a-b).powi(2)).sum::<f64>().sqrt();
     if d>=10.{return None;}let foot=q.player.position;let vis=[0.3f64,1.0,1.6].iter().any(|h|{let t=[foot[0] as f64,foot[1] as f64+h,foot[2] as f64];!self.game.scene.blocks_ray(pos,t)&&!self.game.buildings.blast_blocked(&self.game.world,pos,t,None)});if !vis{return None;}
     /*BOOMARMOR*/let k={let mut def=0f32;for sl in 30u8..34{if let Some(it)=q.player.slots.get(&sl){def+=match it.name.as_str(){"wooden.helmet"=>5.,"bone.helmet"=>10.,"leather.helmet"=>12.,"metal.helmet"=>17.,"santa.hat"|"pumpkin.head"|"witch.hat"|"elf.hat"=>15.,"wood.chestplate"=>10.,"bone.chestplate"=>15.,"leather.chestplate"=>22.,"metal.chestplate"=>27.,"wooden.leggings"=>10.,"bone.leggings"=>15.,"leather.leggings"=>18.,"metal.leggings"=>22.,"wooden.sandals"=>5.,"leather.boots"=>8.,"metal.boots"=>14.,_=>0.};}}if def<=0.{def=revoked_state::pvp::protection(&q.player).0 as f32;}eprintln!("BOOMARMOR id={} def={}",id,def);1.-def.clamp(0.,85.)/100.};if Some(id)==direct{return Some((id,bmax as f32*k,d));}
     Some((id,bdmg(d) as f32*k,d))
    }).collect();
    for (id,dmg,d) in hits{
     let Some(q)=self.peers.get_mut(&id)else{continue;};q.player.health=(q.player.health-dmg).max(0.);
     if let Ok(msg)=self.wire.health(&q.player){let _=q.out.send(vec![msg],now);}
     let death=if q.player.health<=0.{q.player.open_box=None;q.pending_move=None;q.pending_aim=None;q.bag_notice_at=Some(now+1.2);self.wire.player_death(&q.player,name,"rocket.launcher",d as f32,0).ok()}else{None};
     if let Some(ref msgs)=death{let _=q.out.send(msgs.clone(),now);}
     if let Err(e)=self.saves.capture(q.identity.id(),&q.player,now){eprintln!("ROCKET SAVE target={id} reason={e}");}
     if let Some(msgs)=death{for peer in self.peers.values().filter(|x|x.initialized&&x.player.id!=id&&x.remote_players.contains(&id)){let _=peer.out.send(msgs.clone(),now);}}
     if id!=*attacker{if let Some(q)=self.peers.get(attacker){eprintln!("HITLOG world to={}",q.player.id);if let Ok(msg)=self.wire.rpc(q.player.id,"Oxide.PlayerManager$$RpcOnHit",&[wire::Value::Bool(false)]){let _=q.out.send(vec![msg],now);}}}
    }
   }
   for (id,dmg) in ids{let dmg=dmg*boom;if let Err(e)=self.damage_world_object(None,id,dmg,now){eprintln!("WORLD DAMAGE target={id} reason={e}");}}
   let e=revoked_state::world::Entity::new(Arc::from("fx"),Arc::from("Resources/objects/Explosion.prefab"),pos,1.);if let Ok(id)=self.game.world.insert(e){let _=self.game.world.expire_at(id,((now+1.)*1000.) as u64);}
  }
 }
 /*BOTHIT*/fn bot_hit(&mut self,p:&mut Peer,id:u32,dmg:f32,hitbox:i64,now:f64)->io::Result<()>{
 let d=revoked_state::pvp::hit_damage(dmg,hitbox);
 let dead={let Some(b)=self.bots.get_mut(&id)else{return Ok(())};b.player.health=(b.player.health-d).max(0.);eprintln!("BOTHIT id={} hp={:.1}",id,b.player.health);learn_taken(dmg as f64);if b.player.health<=0.{learn_end();}b.player.health<=0.};
 let _=p.out.send(vec![self.wire.rpc(p.player.id,"Oxide.PlayerManager$$RpcOnHit",&[wire::Value::Bool(hitbox==revoked_state::pvp::HEAD_HITBOX)])?],now);
 /*BOTDEATH*//*BOTDEATH2*/if dead&&BOTDEAD.lock().unwrap_or_else(|e|e.into_inner()).insert(id,now).is_none(){if let Some(bb)=self.bots.get(&id){let mut pk:Vec<Vec<u8>>=Vec::new();let wn=p.player.slots.get(&(24+p.player.selected.max(0) as u8)).map(|i|i.name.as_str().to_string()).unwrap_or_else(||"unknown".to_string());let dist=bb.player.position.iter().zip(p.player.position.iter()).map(|(a,b)|(a-b).powi(2)).sum::<f64>().sqrt() as f32;let bname=format!("TESTBOT-{}",id);if let Ok(v)=self.wire.player_death(&bb.player,&p.identity.name(),&wn,dist,hitbox){pk.extend(v);}let mut sl=bb.player.slots.clone();if let Ok(Some(_))=self.game.special.spawn_player_loot(&mut self.game.world,bb.player.position,&bname,&mut sl,now){}if !pk.is_empty(){self.bot_broadcast(p,pk,now);}}}
 Ok(())
 }
 /*REC*/fn rec_w(s:&str){use std::io::Write;if let Ok(mut f)=std::fs::OpenOptions::new().create(true).append(true).open("player_profile.log"){let _=f.write_all(s.as_bytes());}}
 fn rec_mv(pid:u32,now:f64,m:&revoked_state::session::Move,look:f32,item:&str){static L:std::sync::Mutex<f64>=std::sync::Mutex::new(0.);{let mut g=L.lock().unwrap_or_else(|e|e.into_inner());if now-*g<0.1{return}*g=now;}let sp=(m.velocity[0].powi(2)+m.velocity[2].powi(2)).sqrt();Self::rec_w(&format!("MV t={:.2} id={} st={} spd={:.2} vy={:.2} yaw={:.1} look={:.1} x={:.2} y={:.2} z={:.2} item={}\n",now,pid,m.state,sp,m.velocity[1],m.yaw,look,m.position[0],m.position[1],m.position[2],item));}
 fn pvp(&mut self,p:&mut Peer,_claimed:i64,hit:bool,target:u32,ranged:bool,hitbox:i64,now:f64)->io::Result<()> {/*REC*/{let bp=self.bots.get(&target).map(|b|b.player.position);let it=p.player.slots.get(&(24+p.player.selected.max(0) as u8)).map(|i|i.name.as_str().to_string()).unwrap_or_default();let (d,aimok)=match bp{Some(b)=>(p.player.position.iter().zip(b.iter()).map(|(a,c)|(a-c).powi(2)).sum::<f64>().sqrt(),!matches!(revoked_state::strict_ac::aim(p.player.position,Game::yaw(&p.player),p.player.look,b,ranged,false),revoked_state::strict_ac::Aim::Reject)),None=>(-1.,false)};Self::rec_w(&format!("SH t={:.2} id={} tgt={} bot={} dist={:.1} hit={} ranged={} hitbox={} aimok={} look={:.1} item={}\n",now,p.player.id,target,bp.is_some(),d,hit,ranged,hitbox,aimok,p.player.look,it));}/*PVPDBG*/eprintln!("PVPIN target={} hit={} ranged={} bot={} safe={} hp={:.0} sel={}",target,hit,ranged,self.bots.contains_key(&target),self.zones.safe(p.player.position),p.player.health,p.player.selected);
  if !p.initialized||p.mounted.is_some()||p.player.health<=0.||self.zones.safe(p.player.position){return Ok(());}let Some(held_id)=revoked_state::pvp::selected_id(&p.player,&self.game.catalog)else{return Ok(());};let Some(a)=revoked_state::pvp::Attack::selected(&p.player,&self.game.catalog,held_id,ranged)else{if ranged&&p.player.selected>=0{p.out.send(vec![self.wire.slot(p.player.id,&p.player.slots,24+p.player.selected as u8)?],now)?;}return Ok(());};if !revoked_state::strict_ac::attack_timing_ok(ranged,now,p.last_pvp,a.cooldown){return Ok(());}if !ranged{p.last_pvp=now;}
  if ranged{let old=p.player.slots.clone();let slot=24+p.player.selected as u8;let i=p.player.slots.get_mut(&slot).unwrap();i.ammo-=1;if i.durability>0.{i.durability=(i.durability-0.5).max(0.);if i.durability==0.{p.player.slots.remove(&slot);}}p.out.send(self.wire.slot_delta(p.player.id,&old,&p.player.slots)?,now)?;let anim=self.wire.rpc(p.player.id,"PlayerWeapon$$RpcFireAnim",&[])?;for q in self.peers.values().filter(|q|q.initialized){let _=q.out.send(vec![anim.clone()],now);}}
  if !hit{return Ok(());}
  if ranged&&p.replicas.contains(target)&&self.game.world.get(target).is_some_and(|e|matches!(e.kind.as_ref(),"animal"|"barrel"|"piece")||self.game.special.owned_deployable(target)){
   let e=self.game.world.get(target).unwrap();if e.health<=0.||e.animal_dead{return Ok(());}let pos=e.position;let dist=p.player.position.iter().zip(pos).map(|(a,b)|(a-b).powi(2)).sum::<f64>().sqrt();
   let mut a0=p.player.position;let mut b0=pos;a0[1]+=1.6;b0[1]+=if e.kind.as_ref()=="animal"||e.kind.as_ref()=="piece"{1.2}else{0.65};
   let dx=pos[0]-p.player.position[0];let dz=pos[2]-p.player.position[2];let diff=(dx.atan2(dz).to_degrees()-Game::yaw(&p.player)+180.).rem_euclid(360.)-180.;if dist>350.||self.zones.safe(pos)||(dx.hypot(dz)>2.&&diff.abs()>20.){return Ok(());}let n=(dist/4.).ceil().max(1.) as usize;
   let clear=(0..n).all(|i|{let a=std::array::from_fn(|k|a0[k]+(b0[k]-a0[k])*i as f64/n as f64);let b=std::array::from_fn(|k|a0[k]+(b0[k]-a0[k])*(i+1) as f64/n as f64);!self.game.scene.blocks_ray(a,b)&&!self.game.buildings.blocked_except(&self.game.world,a,b,Some(target))&&self.game.terrain.height(b[0],b[2]).is_some_and(|h|h<=b[1]+1.)});
   if !clear{return Ok(());}
   /*BARRELGUN*/let damage=if matches!(e.kind.as_ref(),"animal")||(e.kind.as_ref()=="barrel"&&!ranged){f64::from(a.damage)}else if a.cooldown<0.2{0.75}else if a.cooldown<0.4{0.8}else if a.cooldown<0.8{2.5}else{2.75};if self.damage_world_object(Some(p),target,damage,now).unwrap_or(false){p.out.send(vec![self.wire.rpc(p.player.id,"Oxide.PlayerManager$$RpcOnHit",&[wire::Value::Bool(false)])?],now)?;}
   return Ok(());
  }
  if self.bots.contains_key(&target){let Some(dmg)=revoked_state::pvp::damage(&self.game,&self.zones,&p.player,&self.bots[&target].player,a)else{return Ok(());};return self.bot_hit(p,target,dmg,hitbox,now);}let Some(q)=self.peers.get(&target)else{return Ok(());};if !q.initialized||q.respawn_at.is_some()||q.kick_at.is_some()||(q.god&&self.can_cmd(q,"god"))||q.invisible||q.mounted.is_some(){return Ok(());}let Some(dmg)=revoked_state::pvp::damage(&self.game,&self.zones,&p.player,&q.player,a)else{return Ok(());};
  let verdict=revoked_state::strict_ac::aim(p.player.position,Game::yaw(&p.player),p.player.look,q.player.position,ranged,hitbox==revoked_state::pvp::HEAD_HITBOX);
  let hitbox=match verdict{revoked_state::strict_ac::Aim::Reject=>{if p.ac_evidence.observe_combat(now){eprintln!("AC HIT REJECT player={} target={} reason=server_ray",p.player.id,target);}return Ok(());},revoked_state::strict_ac::Aim::Head=>revoked_state::pvp::HEAD_HITBOX,revoked_state::strict_ac::Aim::Body=>if hitbox==revoked_state::pvp::HEAD_HITBOX{-1}else{hitbox}};
  self.apply_pvp_damage(p,target,dmg,hitbox,now)}
 fn apply_pvp_damage(&mut self,p:&Peer,target:u32,dmg:f32,hitbox:i64,now:f64)->io::Result<()> {
  let Some(q)=self.peers.get_mut(&target)else{return Ok(());};if q.player.health<=0.||!dmg.is_finite()||dmg<=0.{return Ok(());}
  let head=hitbox==revoked_state::pvp::HEAD_HITBOX;let dmg=revoked_state::pvp::hit_damage(dmg,hitbox);
  let weapon=p.player.slots.get(&(24+p.player.selected.max(0) as u8)).map(|i|i.name.as_str()).unwrap_or("unknown");
  let distance=p.player.position.iter().zip(q.player.position).map(|(a,b)|(a-b).powi(2)).sum::<f64>().sqrt() as f32;
  q.player.health=(q.player.health-dmg).max(0.);let dead=q.player.health<=0.;let _=q.out.send(vec![self.wire.health(&q.player)?],now);
  eprintln!("HITLOG player to={} head={}",p.player.id,head);/*HITLOG*/let _=p.out.send(vec![self.wire.rpc(p.player.id,"Oxide.PlayerManager$$RpcOnHit",&[wire::Value::Bool(head)])?],now);
  let mut death=Vec::new();if dead{q.player.open_box=None;q.pending_move=None;q.pending_aim=None;q.bag_notice_at=Some(now+1.2);death=self.wire.player_death(&q.player,p.identity.name(),weapon,distance,hitbox)?;let _=q.out.send(death.clone(),now);eprintln!("PLAYER DEATH id={target} attacker={} weapon={weapon} hitbox={hitbox}",p.player.id);}
  if let Err(e)=self.saves.capture(q.identity.id(),&q.player,now){eprintln!("PLAYER SAVE id={target}: {e}");}
  if dead{if p.remote_players.contains(&target){let _=p.out.send(death.clone(),now);}for peer in self.peers.values().filter(|x|x.initialized&&x.player.id!=target&&x.remote_players.contains(&target)){let _=peer.out.send(death.clone(),now);}}
  Ok(())
 }
 fn game_over(&self,p:&mut Peer,now:f64)->io::Result<()> {
  p.player.health=0.;p.player.open_box=None;p.pending_move=None;p.pending_aim=None;p.bag_notice_at=Some(now+1.2);
  let death=self.wire.player_death(&p.player,"World","fall",0.,0)?;let mut own=vec![self.wire.health(&p.player)?];own.extend(death.clone());let _=p.out.send(own,now);
  for q in self.peers.values().filter(|q|q.initialized&&q.player.id!=p.player.id&&q.remote_players.contains(&p.player.id)){let _=q.out.send(death.clone(),now);}eprintln!("PLAYER DEATH id={} source=world",p.player.id);Ok(())
 }
 fn respawn(&mut self,p:&mut Peer,bag:Option<u32>,now:f64)->io::Result<()> {self.respawn_inner(p,bag,now,false)}
 fn respawn_inner(&mut self,p:&mut Peer,bag:Option<u32>,now:f64,force:bool)->io::Result<()> {if p.respawn_at.is_some()||now-p.last_respawn<3.||(!force&&p.player.health>0.)||!p.initialized{return Ok(());}let old=p.player.id;let id=self.next;if id>=10000{return Err(error("restart required"));}let pos=bag.and_then(|id|self.game.special.bag_position(&self.game.world,id,&p.identity.id().to_ascii_uppercase())).unwrap_or(self.game.spawn_position(self.game.spawn_index(id))?);if p.player.health<=0.{let starter=self.game.spawn_local(id,self.game.spawn_index(id),now)?;self.game.drop_dead_loot(&mut p.player,p.identity.name(),now)?;self.game.respawn_local(&mut p.player,id,pos,now)?;p.player.slots=starter.slots;p.player.selected=starter.selected;self.saves.capture(p.identity.id(),&p.player,now)?;self.capture_extra(now);}else if force{self.game.dev_respawn_local(&mut p.player,id,pos,now)?;}else{return Ok(());}self.next+=1;p.last_respawn=now;p.ac_evidence=Default::default();p.respawn_at=Some(now+0.5);p.login_anchor=Some((p.player.position,now+6.));p.ready_at=None;p.bag_notice_at=None;p.door_after_code=None;p.invisible=false;p.motion=Default::default();p.initialized=false;p.out.chat_owner.store(0,Ordering::Release);p.list_sig.clear();p.cupboard_sig=None;p.safe_sig=None;p.rad_sig=None;p.rad_poison=0.;p.protection_sig=None;p.next_zone=now;p.pending_move=None;p.pending_aim=None;p.aim=false;p.seat_viewers.clear();if let Some(v)=p.mounted.take(){self.vehicle_falls.insert(v,0.);let _=p.out.send(vec![revoked_state::vehicle::owner_packet(v,false)],now);}p.lock_target=None;eprintln!("NET RESPAWN old={old} new={id}");let destroy=network_wire::remove(old,true);let mut retire:Vec<_>=p.remote_players.iter().map(|&id|network_wire::remove(id,true)).collect();retire.push(destroy.clone());p.out.send(retire,now)?;p.remote_players.clear();for q in self.peers.values_mut(){if q.remote_players.remove(&old){let _=q.out.send(vec![destroy.clone()],now);}}self.saves.capture(p.identity.id(),&p.player,now)?;Ok(())}
 fn apply(&mut self,p:&mut Peer,mut cmd:Command,now:f64,motion_now:f64)->io::Result<()>{
  if cmd.owner!=p.player.id{return Err(error("ownership"));}
  if p.respawn_at.is_some()&&!matches!(&cmd.action,Action::Chat(_)|Action::Console(_)){return Ok(());}
  if let Action::Respawn(bag)=cmd.action{return self.respawn(p,bag,now);}
  if matches!(&cmd.action,Action::ResetCharacter){if !p.initialized||now-p.last_respawn<3.||p.god&&self.can_cmd(p,"god"){return Ok(());}if p.player.health<=0.{return self.respawn(p,None,now);}p.player.health=0.;p.pending_move=None;p.player.open_box=None;return self.game_over(p,now);}
  // Match SOLO default REVOKED_BLOCK_CLIENT_FX=1: client effects are never relayed.
  if matches!(&cmd.action,Action::IgnoredClientFx){return Ok(());}
  if let Action::Pickup(sid)|Action::InteractComponent(sid,_)=&cmd.action{if (1000008..=1000013).contains(sid){if p.initialized{return self.lucky_seat(p,*sid,now);}return Ok(());}if (1000001..1000008).contains(sid){eprintln!("TERMINAL CLICK player={} id={} act={:?}",p.player.id,sid,&cmd.action);if p.initialized{return self.lucky_open(p,*sid,now);}}}
  if p.player.open_box.map_or(false,|ob|(1000001..1000008).contains(&ob))&&matches!(&cmd.action,Action::Drag(..)|Action::Split(..)|Action::ExternalDrag(..)|Action::ExternalDrop(..)|Action::Drop(..)|Action::Consume(..)|Action::StopLoot|Action::InteractComponent(..)){eprintln!("BET ACT player={} act={:?}",p.player.id,&cmd.action);}
  if matches!(&cmd.action,Action::ExitSeat){if p.initialized{return self.exit_seat(p,now);}return Ok(());}
  if p.mounted.is_some()&&!matches!(&cmd.action,Action::Chat(_)|Action::Console(_)|Action::ClientInfo(..)){return Ok(());}
  if (p.invisible||p.motion.active())&&!matches!(&cmd.action,Action::Ready|Action::Move(_)|Action::Look(_)|Action::Chat(_)|Action::Console(_)|Action::ClientInfo(..)|Action::Respawn(_)){return Ok(());}
  if let Action::Craft(_,_,ref mut skin)=cmd.action{if self.skin_denied.contains(&p.identity.id().to_ascii_uppercase()){*skin=-1;}}

  if p.player.health<=0.&&!matches!(&cmd.action,Action::Ready|Action::Chat(_)|Action::Console(_)|Action::ClientInfo(..)){return Ok(());}
  // Only the already-migrated resource interactions are permitted through this legacy game packet.
  if let Action::Harvest(target)=cmd.action{if self.peers.contains_key(&target){if let Some(item)=u8::try_from(p.player.selected).ok().filter(|v|*v<6).and_then(|v|p.player.slots.get(&(24+v))).and_then(|it|self.game.catalog.items.get(&it.name)){return self.pvp(p,i64::from(item.id),true,target,false,-1,now);}return Ok(());}}
  if let Action::SpearLaunch(item,origin,angles)=cmd.action{
   if !p.initialized||self.zones.safe(p.player.position){return Ok(());}let old=p.player.slots.clone();
   if (0..6).contains(&p.player.selected)&&p.player.slots.get(&(24+p.player.selected as u8)).is_some_and(|i|i.name=="explosive.charge"){
    if self.world_charges.len()>=128||p.mounted.is_some(){return Ok(());}
    match self.game.place_game_charge_target(&mut p.player,origin,angles,now){
     Ok((id,target))=>{/*BOOMORIG*/BOOMS.with(|c|{c.borrow_mut().0.insert(id,(p.player.id,p.identity.name().to_string()));});self.world_charges.push((now+10.,id,target));p.last_pvp=now;self.saves.capture(p.identity.id(),&p.player,now)?;let mut own=self.wire.slot_delta(p.player.id,&old,&p.player.slots)?;let visual=spawn_wire::weapon_delta(&p.player,&self.visuals).map_err(werr)?;let anim=self.wire.rpc(p.player.id,"PlayerWeapon$$RpcFireAnim",&[])?;own.extend([visual.clone(),anim.clone()]);p.out.send(own,now)?;for q in self.peers.values().filter(|q|q.initialized){let _=q.out.send(vec![visual.clone(),anim.clone()],now);}}
     Err(e)=>eprintln!("GAME CHARGE REJECT player={} reason={e}",p.player.id),
    }return Ok(());
   }
   if (0..6).contains(&p.player.selected)&&p.player.slots.get(&(24+p.player.selected as u8)).is_some_and(|i|i.name=="rocket.launcher"){
    if self.world_rockets.len()>=128||now<p.next_pvp||now-p.last_pvp<1.{return Ok(());}let targets:Vec<_>=self.peers.values().filter(|q|q.initialized&&q.player.health>0.&&!q.invisible&&q.kick_at.is_none()&&q.respawn_at.is_none()).map(|q|(q.player.id,q.player.position)).collect();match self.game.launch_world_rocket_with_players(&mut p.player,origin,angles,now,&targets){Ok((pos,direct,flight))=>{self.world_rockets.push((now+flight,pos,direct,Some((p.player.id,p.identity.name().to_string()))));p.last_pvp=now;p.next_pvp=now+1.;self.saves.capture(p.identity.id(),&p.player,now)?;let mut msgs=self.wire.slot_delta(p.player.id,&old,&p.player.slots)?;let anim=self.wire.rpc(p.player.id,"PlayerWeapon$$RpcFireAnim",&[])?;msgs.push(anim.clone());p.out.send(msgs,now)?;for q in self.peers.values().filter(|q|q.initialized){let _=q.out.send(vec![anim.clone()],now);}},Err(e)=>eprintln!("ROCKET REJECT player={} reason={e}",p.player.id)}return Ok(());
   }let targets:Vec<_>=self.peers.values().filter(|q|q.initialized&&q.player.health>0.&&!q.invisible&&q.mounted.is_none()&&q.kick_at.is_none()).map(|q|(q.player.id,q.player.position)).collect();
   if now<p.next_pvp{return Ok(());}let (target,animal)=match self.game.launch_spear(&mut p.player,item,origin,angles,&targets,now){Ok(v)=>v,Err(e)=>{eprintln!("SPEAR REJECT player={} reason={e}",p.player.id);return Ok(());}};p.last_pvp=now;p.next_pvp=now+0.9;self.saves.capture(p.identity.id(),&p.player,now)?;
   let visual=spawn_wire::weapon_delta(&p.player,&self.visuals).map_err(werr)?;let anim=self.wire.rpc(p.player.id,"PlayerWeapon$$RpcFireAnim",&[])?;let mut own=vec![anim.clone()];own.extend(self.wire.slot_delta(p.player.id,&old,&p.player.slots)?);own.push(visual.clone());p.out.send(own,now)?;for q in self.peers.values().filter(|q|q.initialized){let _=q.out.send(vec![visual.clone(),anim.clone()],now);}
   if let Some(target)=target{if animal{let _=self.damage_world_object(Some(p),target,35.,now);}else{let Some(q)=self.peers.get(&target)else{return Ok(());};if q.god&&self.can_cmd(q,"god"){return Ok(());}let a=revoked_state::pvp::Attack{damage:35.,cooldown:0.9,ranged:true};if let Some(dmg)=revoked_state::pvp::damage(&self.game,&self.zones,&p.player,&q.player,a){self.apply_pvp_damage(p,target,dmg,-1,now)?;}}}return Ok(());
  }
  if let Action::GameShot(item,hit,target,hitbox)=cmd.action{return self.pvp(p,item,hit,target,true,hitbox,now);}
  if let Action::GameToolHit(item,hit,target,hitbox,_)=cmd.action{
   if !hit||!p.initialized||!(0..6).contains(&p.player.selected)||!p.player.slots.contains_key(&(24+p.player.selected as u8)){return Ok(());}
   let held_lock=p.player.slots.get(&(24+p.player.selected as u8)).is_some_and(|i|matches!(i.name.as_str(),"keylock"|"codelock"));
   if held_lock{if let Some(id)=self.lock_target_for(p,target,p.player.position){cmd.action=Action::Keylock(id);}else{return Ok(());}}
   else if self.peers.contains_key(&target){return self.pvp(p,item,hit,target,false,hitbox,now);}
   else{let resource=self.game.world.get(target).is_some_and(|e|matches!(e.kind.as_ref(),"barrel"|"animal"|"piece"))||self.game.special.owned_deployable(target);if !resource&&!p.player.slots.get(&(24+p.player.selected as u8)).and_then(|i|self.game.catalog.items.get(&i.name)).is_some_and(|d|i64::from(d.id)==item){return Ok(());}cmd.action=Action::Harvest(target);}
  }
  if let Action::Harvest(target)=cmd.action{if p.initialized&&(0..6).contains(&p.player.selected)&&p.player.slots.get(&(24+p.player.selected as u8)).is_some_and(|i|matches!(i.name.as_str(),"keylock"|"codelock")){if let Some(id)=self.lock_target_for(p,target,p.player.position){cmd.action=Action::Keylock(id);}}}

  if let Action::Build(ref req)=cmd.action{if p.player.selected>=0&&p.player.slots.get(&(24+p.player.selected as u8)).is_some_and(|i|matches!(i.name.as_str(),"keylock"|"codelock")){if let Some(id)=self.lock_target_for(p,req.target,req.pos){cmd.action=Action::Keylock(id);}else{return p.out.send(vec![self.wire.server_chat(p.player.id,"Замок: рядом нет доступного объекта без замка")?],now);}}}
  if let Action::Build(ref req)=cmd.action{if p.initialized&&p.mounted.is_none(){let old=p.player.slots.clone();let mut req=req.clone();if p.player.selected>=0&&p.player.slots.get(&(24+p.player.selected as u8)).is_some_and(|it|it.name=="building.plan"){req.index=self.build_map.resolve(req.index);}if self.can_cmd(p,"piece")&&p.player.selected>=0&&p.player.slots.get(&(24+p.player.selected as u8)).is_some_and(|it|it.name=="building.plan"){if let Some(i)=p.plan_piece{req.index=i as i64;}}let allow_skin=!self.skin_denied.contains(&p.identity.id().to_ascii_uppercase());match self.game.place_building_with_skins(&mut p.player,&p.identity.id().to_ascii_uppercase(),req.clone(),allow_skin){Ok(id)=>{eprintln!("BUILD OK player={} id={id} index={}",p.player.id,req.index);self.finish_removed_vehicles(p,now);self.saves.capture(p.identity.id(),&p.player,now)?;self.capture_extra(now);p.out.send(self.wire.slot_delta(p.player.id,&old,&p.player.slots)?,now)?;if p.player.selected>=0&&old.get(&(24+p.player.selected as u8))!=p.player.slots.get(&(24+p.player.selected as u8)){let msg=spawn_wire::weapon_delta(&p.player,&self.visuals).map_err(werr)?;p.out.send(vec![msg.clone()],now)?;for q in self.peers.values(){let _=q.out.send(vec![msg.clone()],now);}}},Err(e)=>{eprintln!("BUILD REJECT player={} index={} reason={e}",p.player.id,req.index);p.out.send(vec![self.wire.server_chat(p.player.id,&e.to_string())?],now)?;}}}return Ok(());}
  if let Action::BuildShort(_,id)=cmd.action{if p.initialized&&(0..6).contains(&p.player.selected)&&p.player.slots.get(&(24+p.player.selected as u8)).is_some_and(|i|matches!(i.name.as_str(),"keylock"|"codelock")){if let Some(target)=self.lock_target_for(p,id,p.player.position){cmd.action=Action::Keylock(target);}else{return Ok(());}}}
  if let Action::BuildShort(hash,id)=cmd.action{if p.initialized&&p.mounted.is_none()&&p.replicas.contains(id){let acc=p.identity.id().to_ascii_uppercase();if hash==29496{let old=p.player.slots.clone();match self.game.pickup_building(&mut p.player,&acc,id){Ok(name)=>{if p.player.open_box==Some(id){p.player.open_box=None;}for q in self.peers.values_mut(){if q.player.open_box==Some(id){q.player.open_box=None;}}self.saves.capture(p.identity.id(),&p.player,now)?;self.capture_extra(now);self.next_cup_sync=0.;p.out.send(self.wire.slot_delta(p.player.id,&old,&p.player.slots)?,now)?;p.out.send(vec![self.wire.server_chat(p.player.id,&format!("Поднято: {name}"))?],now)?;},Err(e)=>{p.out.send(vec![self.wire.server_chat(p.player.id,&e.to_string())?],now)?;}}}else if hash==29351&&self.game.remove_building(&p.player,&acc,id).is_ok(){self.capture_extra(now);}else if hash==29902{let old=p.player.slots.clone();if self.game.upgrade_building(&mut p.player,&acc,id,now).is_ok(){self.saves.capture(p.identity.id(),&p.player,now)?;self.capture_extra(now);self.next_cup_sync=0.;let e=self.game.world.get(id).ok_or_else(||error("missing piece"))?;let mut msgs=vec![self.wire.piece_health(e)?];msgs.extend(self.wire.piece_grade(e,true)?);p.out.send(msgs.clone(),now)?;p.out.send(self.wire.slot_delta(p.player.id,&old,&p.player.slots)?,now)?;for q in self.peers.values().filter(|q|q.initialized&&q.replicas.contains(id)){let _=q.out.send(msgs.clone(),now);}}}}return Ok(());}
  if let Action::Aim(value)=cmd.action {
   if p.initialized&&p.aim!=value{p.aim=value;p.pending_aim=Some(value);}return Ok(());
  }
  if let Action::Chat(ref text)|Action::Console(ref text)=cmd.action{
   let seq=CHAT_SEQ.fetch_add(1,Ordering::Relaxed);let start=Instant::now();eprintln!("CHAT_APPLY seq={seq} sender={} bytes={} initialized={} uptime={now:.3}",p.player.id,text.len(),p.initialized);
   // An admitted session may send ordinary chat while waiting for its avatar. Commands still require initialization.
   // Chat is permitted for all initialized accounts, subject to explicit moderation.
   let mut clean=network_wire::chat_text(text);
   if matches!(&cmd.action,Action::Console(_))&&!clean.starts_with('/'){clean.insert(0,'/');}
   if clean.is_empty(){eprintln!("CHAT_REJECT seq={seq} reason=empty");return Ok(());}
   if clean.starts_with('/') {
    if !p.initialized{eprintln!("CHAT_REJECT seq={seq} reason=command_not_initialized");return Ok(());}eprintln!("CHAT_COMMAND seq={seq} sender={}",p.player.id);let mut parts:Vec<_>=clean[1..].split_whitespace().collect();let lower=parts.first().map(|s|s.to_lowercase()).unwrap_or_default();if !parts.is_empty(){parts[0]=&lower;}
    if parts.first().copied()==Some("apkproof"){
      if self.is_admin(p.identity.id())&&self.can_cmd(p,"help")&&!p.ac_normal&&p.kick_at.is_none(){if let [_,digest]=parts.as_slice(){if Self::apk_proof_valid(digest){p.apk_proof=Some(((*digest).to_owned(),now+300.));}}}
      return Ok(());
    }
    if matches!(parts.first().copied(),Some("shop"|"buy"|"balance")){if !p.initialized||p.player.health<=0.||p.invisible||p.motion.active(){return Ok(());}let old=p.player.slots.clone();let answer=match parts.as_slice(){["shop"]=>format!("Баланс: {} | {} | /buy <предмет>",p.player.coins,self.game.shop.describe()),["balance"]=>format!("Баланс: {} монет",p.player.coins),["buy",name]=>{let name=self.game.shop.canonical(&self.game.catalog,name).unwrap_or(name).to_string();match self.game.shop.price(&name){Some(price)=>match self.game.shop.buy(&mut p.player,&self.game.catalog,&name,price){Ok(())=>{self.saves.capture(p.identity.id(),&p.player,now)?;format!("Куплено: {name}; баланс {}",p.player.coins)},Err(e)=>e.to_string()},None=>"Предмет отсутствует в магазине".into()}},_=>"/shop /buy <предмет> /balance".into()};let mut msgs=self.wire.slot_delta(p.player.id,&old,&p.player.slots)?;msgs.push(self.wire.balance(&p.player)?);msgs.push(self.wire.server_chat(p.player.id,&answer)?);return p.out.send(msgs,now);}
    if matches!(parts.first().copied(),Some("kit"|"kits")){if !p.initialized||p.player.health<=0.||p.invisible||p.motion.active(){return Ok(());}let old=p.player.slots.clone();let name=parts.get(1).copied().unwrap_or("");let answer=self.kits.redeem(&mut p.player,&self.game.catalog,p.identity.id(),name,unix()? as u64).unwrap_or_else(|e|e.to_string());if old!=p.player.slots{self.saves.capture(p.identity.id(),&p.player,now)?;self.capture_extra(now);p.out.send(self.wire.slot_delta(p.player.id,&old,&p.player.slots)?,now)?;}return p.out.send(vec![self.wire.server_chat(p.player.id,&answer)?],now);}
    let answer=match parts.as_slice(){["adminpanel"]=>{if !self.can_cmd(p,"help"){"Нет прав доступа к админ-панели".into()}else{let groups=[("Игроки",[("tp","/tp <игрок>"),("tphere","/tphere <игрок>"),("kick","/kick <игрок> <причина>"),("ban","/ban <игрок> <время> <причина>"),("unban","/unban <ID>"),("mute","/mute <игрок> <время> <причина>")].as_slice()),("Сервер",[("save","/save"),("day","/day"),("night","/night"),("banlist","/banlist"),("items","/items"),("heal","/heal")].as_slice())];let mut lines=vec!["ADMIN PANEL | 8877".to_string()];for (group,cmds) in groups{let allowed=cmds.iter().filter(|(name,_)|self.can_cmd(p,name)).map(|(_,hint)|*hint).collect::<Vec<_>>();if !allowed.is_empty(){lines.push(format!("{group}: {}",allowed.join(" | ")));}}eprintln!("ADMIN_PANEL opened player={}",p.player.id);lines.join("\n")}},["help"|"команды"] if self.can_cmd(p,"help")&&self.is_admin(p.identity.id())=>"/help /pos /list /kit /link /tgcode; DEV: /ban /unban /banlist /mute /unmute /day /night /time /hide /name /admin /moderator /media /acnormal /god /kitpvp /team /workbench /item /give /items /tp /tphere /bringall /spawn /spawns /addspawn /delspawn /tpspawn /repair /ammo /clear /heal /healall /hp /recycler /delcycler /furnace /anvil /box /put /take /cupboard /vending /bag /buggy /copter /starter /coins /givecoins /animal /crates /prefabs /kick /save /respawn /place /piece /upgrade /zones /zone /delzone /teamsync /skins".to_owned()+if self.is_dev(p.identity.id()){" /invis /vanish /fly /noclip /speed /map /createpos /delpos /col /wall /cols /delcol /dev /devs"}else{""},["help"|"команды"] if self.can_cmd(p,"help")=>"/help /tp /tphere /tpspawn /item /give /god /ban /unban /banlist".into(),["help"|"команды"]=>"/help /pos /list /kit /link /tgcode".into(),["pos"]=>format!("Position: {:.2} {:.2} {:.2}",p.player.position[0],p.player.position[1],p.player.position[2]),["list"]=>std::iter::once(p.identity.name()).chain(self.peers.values().filter(|q|q.initialized).map(|q|q.identity.name())).collect::<Vec<_>>().join(", "),
    ["save"] if self.can_cmd(p,"save")=>{self.saves.capture(p.identity.id(),&p.player,now)?;self.capture_active(now);self.capture_extra(now);"Сохранение мира и игроков поставлено в очередь".into()},_=>match /*BOTROUTE*/(if matches!(parts.first().copied(),Some("spawnbot"|"removebot"|"botarmor"|"botitem"))&&self.is_dev(p.identity.id()){{/*BOTFULL*/let r=self.bot_cmd(p,&parts,now);if parts.first().copied()==Some("spawnbot")&&r.is_ok(){let _=self.bot_cmd(p,&["botitem","hunting.rifle"],now);let _=self.bot_cmd(p,&["botarmor","on"],now);}r.map(Some)}}else{self.dev_cmd(p,&parts,now)}){Ok(Some(v))=>v,Ok(None)=>"Команда не реализована или нет прав".into(),Err(e)=>e.to_string()}};
    return p.out.send(vec![self.wire.server_chat(p.player.id,&answer)?],now);
   }
   if let Some(m)=self.moderation.mute(p.identity.id(),unix()?){eprintln!("CHAT_REJECT seq={seq} reason=muted");return p.out.send(vec![self.wire.server_chat(p.player.id,&format!("Вы в муте {}. Причина: {}",m.span(unix()?),m.reason))?],now);}
   if matches!(clean.as_str(),"+"|"-"){self.night_poll.vote(&p.identity.id().to_ascii_uppercase(),clean=="+",now);}
   let name=p.identity.name();let mut prefix=if self.is_dev(p.identity.id())&&!p.ac_normal&&!self.hidden.contains(&p.identity.id().to_ascii_uppercase()){"<color=#FF2A2A>[DEV]</color> ".to_string()}else{String::new()};if !p.ac_normal{if let Some(r)=self.roles.get(p.identity.id()){prefix.push_str(r.tag());prefix.push(' ');}}if let Some(t)=self.teams.get(&p.identity.id().to_ascii_uppercase()){prefix.push_str(&format!("<color=#9A9A9A>[{}]</color> ",t.name));}let shown=format!("{prefix}<color=#2A9EEF>{name}</color>: <color=#FFFFFF>{clean}</color>");
   let sender=format!("{prefix}{name}");let(mut delivered,mut failed,mut deferred)=(0,0,0);for recipient in std::iter::once(p).chain(self.peers.values_mut()){if recipient.kick_at.is_some(){continue;}if !recipient.initialized{let n=sender.len()+shown.len()+32;if recipient.deferred_chat_bytes.saturating_add(n)>2*1024*1024{failed+=1;eprintln!("CHAT_REJECT seq={seq} recipient={} reason=deferred_memory_budget",recipient.player.id);recipient.out.close();continue;}recipient.deferred_chat_bytes+=n;recipient.deferred_chat.push_back((seq,sender.clone(),shown.clone()));deferred+=1;eprintln!("CHAT_DEFER seq={seq} recipient={}",recipient.player.id);continue;}let msg=match self.wire.chat(recipient.player.id,&sender,&shown){Ok(v)=>v,Err(e)=>{failed+=1;eprintln!("CHAT encode failed recipient={}: {e}",recipient.player.id);continue;}};eprintln!("CHAT_FANOUT seq={seq} recipient={} packet={:016x}",recipient.player.id,chat_fingerprint(&msg));if let Err(e)=recipient.out.chat(recipient.player.id,msg,now){failed+=1;eprintln!("CHAT delivery failed recipient={}: {e}",recipient.player.id);}else{delivered+=1;}}eprintln!("CHAT_RESULT seq={seq} accepted={delivered} deferred={deferred} failed={failed} elapsed_ms={}",start.elapsed().as_millis());return Ok(());
  }
  if p.initialized {
   let acc=p.identity.id().to_ascii_uppercase();
   match &cmd.action {
    Action::TeamCreate(name)=>{let result=self.teams.create(&acc,p.identity.name(),name);let answer=result.as_ref().map(|_|"Team created".to_string()).unwrap_or_else(|e|e.to_string());p.out.send(vec![self.wire.rpc(p.player.id,"Oxide.PlayerTeam$$RpcCreateTeamResponse",&[wire::Value::Bool(result.is_ok()),wire::Value::String(Some(answer))])?],now)?;if result.is_ok(){self.capture_extra(now);self.push_teams(p,now)?;}return Ok(());},
    Action::TeamInvite(who)=>{if let Some(id)=self.find_peer(who){let q=&self.peers[&id];let target=q.identity.id().to_ascii_uppercase();if let Ok(name)=self.teams.invite(&acc,&target,now){q.out.send(vec![self.wire.rpc(id,"Oxide.PlayerTeam$$RpcSendTeamInvite",&[wire::Value::String(Some(name))])?],now)?;}}return Ok(());},
    Action::TeamAnswer(accept)=>{if self.teams.answer(&acc,p.identity.name(),*accept,now).is_ok(){self.capture_extra(now);self.push_teams(p,now)?;}return Ok(());},
    Action::TeamLeave=>{if self.teams.leave(&acc).is_ok(){self.capture_extra(now);self.push_teams(p,now)?;}return Ok(());},
    Action::TeamKick(who)=>{let target=self.find_peer(who).and_then(|id|self.peers.get(&id)).map(|q|q.identity.id().to_ascii_uppercase()).unwrap_or_else(||who.to_ascii_uppercase());if self.teams.kick(&acc,&target).is_ok(){self.capture_extra(now);self.push_teams(p,now)?;}return Ok(());},
    Action::Landed(_)=>{let hp=p.player.health;if self.game.landed(&mut p.player,now){if p.god&&self.can_cmd(p,"god"){p.player.health=hp;}if p.player.health<=0.{p.player.open_box=None;p.pending_move=None;self.game_over(p,now)?;}else{p.out.send(vec![self.wire.health(&p.player)?],now)?;}}return Ok(());},
    Action::StoreBuy(name,price)=>{let old=p.player.slots.clone();let name=self.game.shop.canonical(&self.game.catalog,name).unwrap_or(name).to_string();let result=self.game.shop.buy(&mut p.player,&self.game.catalog,&name,*price);if result.is_ok(){self.saves.capture(p.identity.id(),&p.player,now)?;}let mut msgs=self.wire.slot_delta(p.player.id,&old,&p.player.slots)?;msgs.push(self.wire.balance(&p.player)?);if let Err(e)=result{msgs.push(self.wire.server_chat(p.player.id,&e.to_string())?);}p.out.send(msgs,now)?;return Ok(());},
    Action::Reload(_item,_send)=>{if now-p.last_reload<0.5{return Ok(());}p.last_reload=now;let old=p.player.slots.clone();let Some(item)=revoked_state::pvp::selected_id(&p.player,&self.game.catalog)else{return Ok(());};let slot=24+p.player.selected as u8;let success=revoked_state::game_items::reload(&mut p.player,&self.game.catalog,item,self.is_admin(p.identity.id())&&!p.ac_normal).unwrap_or(false);if success{let msg=self.wire.rpc(p.player.id,"PlayerWeapon$$RpcReload",&[])?;p.out.send(vec![msg.clone()],now)?;for q in self.peers.values().filter(|q|q.initialized){let _=q.out.send(vec![msg.clone()],now);}p.out.send(self.wire.slot_delta(p.player.id,&old,&p.player.slots)?,now)?;}p.out.send(vec![self.wire.slot(p.player.id,&p.player.slots,slot)?],now)?;return Ok(());},
    Action::FireAnim=>{if now-p.last_anim>=0.085&&p.player.selected>=0&&p.player.slots.contains_key(&(24+p.player.selected as u8)){p.last_anim=now;let msg=self.wire.rpc(p.player.id,"PlayerWeapon$$RpcFireAnim",&[])?;for q in self.peers.values().filter(|q|q.initialized){let _=q.out.send(vec![msg.clone()],now);}}return Ok(());},
    Action::ClientInfo(category,info)=>{if now-p.last_info>=2.{p.last_info=now; // Do not log credentials or untrusted diagnostic content.
      eprintln!("CLIENT INFO netId={} category={} bytes={}",p.player.id,category,info.len());}return Ok(());},
    Action::ClearCupboard(id)=>{if p.replicas.contains(*id)&&self.game.special.accessible(&self.game.world,*id,p.player.position)&&self.game.special.clear_cupboard(*id,&acc).is_ok(){p.out.send(vec![self.wire.rpc(p.player.id,"Oxide.PlayerInteraction$$RpcUpdateCupboardInfo",&[wire::Value::I(0)])?],now)?;self.next_cup_sync=0.;self.sync_cupboards(Some(p),now,false);self.capture_extra(now);}return Ok(());},
    Action::ShopAdd(id,item,amount,cost,price)=>{if p.replicas.contains(*id)&&p.player.open_box==Some(*id)&&self.game.special.accessible(&self.game.world,*id,p.player.position)&&self.game.special.allowed(*id,&acc)&&self.game.special.shop_add(*id,&acc,&self.game.catalog,item,*amount,cost,*price).is_ok(){self.capture_extra(now);self.shop_refresh(p,*id,now)?;}return Ok(());},
    Action::ShopRemove(id,order)=>{if p.replicas.contains(*id)&&p.player.open_box==Some(*id)&&self.game.special.accessible(&self.game.world,*id,p.player.position)&&self.game.special.allowed(*id,&acc)&&self.game.special.shop_remove(*id,&acc,*order).is_ok(){self.capture_extra(now);self.shop_refresh(p,*id,now)?;}return Ok(());},
    Action::ShopBuy(id,order,n)=>{if p.replicas.contains(*id)&&p.player.open_box==Some(*id)&&self.game.special.allowed(*id,&acc)&&self.game.special.accessible(&self.game.world,*id,p.player.position){let old=p.player.slots.clone();match self.game.special.shop_buy(*id,&mut p.player.slots,&self.game.catalog,*order,*n){Ok(())=>{self.saves.capture(p.identity.id(),&p.player,now)?;self.capture_extra(now);p.out.send(self.wire.slot_delta(p.player.id,&old,&p.player.slots)?,now)?;self.box_update(Some(p),*id,now)?;self.shop_refresh(p,*id,now)?;},Err(e)=>p.out.send(vec![self.wire.server_chat(p.player.id,&e.to_string())?],now)?}}return Ok(());},
    Action::StopLoot=>{if let Some(id)=p.player.open_box.take(){/*LUCKY_CLOSE*/if self.game.special.boxes.get(&id).is_some_and(|b|b.panel=="terminal"){let (u,ph)=*LUCKY_T.lock().unwrap_or_else(|e|e.into_inner());if ph==1||ph==3{let s=((u-now).max(0.) as f32)+if ph==3{30.}else{0.};if let Ok(m)=self.wire.lucky_next(id,0u8,s){p.out.send(vec![m],now)?;}}}if self.game.special.boxes.get(&id).is_some_and(|b|b.panel=="playerloot"){self.remove_empty_container(p,id,now)?;}}return Ok(());},
    Action::Pickup(id)|Action::InteractComponent(id,_) if p.player.selected>=0&&p.player.slots.get(&(24+p.player.selected as u8)).is_some_and(|it|matches!(it.name.as_str(),"keylock"|"codelock"))&&self.lock_target_for(p,*id,p.player.position)==Some(*id)=>{let owner=p.player.id;return self.apply(p,Command{owner,action:Action::Keylock(*id)},now,now);},
    Action::Pickup(id)|Action::InteractComponent(id,_) if self.game.buildings.door(*id).is_some()=>{return self.door_interact(p,*id,now);},
    Action::InteractComponent(id,comp) if self.game.world.get(*id).is_some_and(|e|e.kind.as_ref()=="mining_quarry")=>{return self.open_box(p,if *comp==1{*id}else{revoked_state::special::QUARRY_FUEL_BASE+*id},now);},
    Action::Pickup(id) if self.game.world.get(*id).is_some_and(|e|e.kind.as_ref()=="mining_quarry")=>{return self.open_box(p,revoked_state::special::QUARRY_FUEL_BASE+*id,now);},
    Action::InteractComponent(id,comp) if {let k=self.game.world.get(*id).map(|e|{let k:&str=e.kind.as_ref();k.to_string()});eprintln!("ICLOG interact id={} comp={} kind={:?}",id,comp,k);false}=>{}
 Action::Pickup(id) if {let k=self.game.world.get(*id).map(|e|{let k:&str=e.kind.as_ref();k.to_string()});eprintln!("ICLOG pickup id={} kind={:?}",id,k);false}=>{}
 Action::Pickup(id)|Action::InteractComponent(id,_) if self.game.world.get(*id).is_some_and(|e|e.kind.as_ref()=="candles")=>{/*LAMP1 LAMP2*/
  use std::cell::RefCell;use std::collections::HashSet;
  thread_local!{static LAMP:RefCell<HashSet<u32>>=RefCell::new(HashSet::new());}
  let id=*id;
  let on=LAMP.with(|s|{let mut s=s.borrow_mut();if s.remove(&id){false}else{s.insert(id);true}});
  let mut msgs:Vec<Vec<u8>>=Vec::new();
  if let Some(e)=self.game.world.get(id){
   match self.wire.lamp_state(e,on){Ok(m)=>msgs.push(m),Err(er)=>eprintln!("CANDLE no Lamp id={id} err={er}")}
   if let Ok(m)=self.wire.comp_rpc_all(e,"System.Void Oxide.Lamp::RpcInteract(System.Boolean)",&[u8::from(on)]){msgs.extend(m);}
  }
  eprintln!("CANDLE id={id} on={on} msgs={}",msgs.len());
  if !msgs.is_empty(){let _=p.out.send(msgs.clone(),now);for q in self.peers.values().filter(|q|q.initialized&&q.replicas.contains(id)){let _=q.out.send(msgs.clone(),now);}}
  return Ok(());
 }
 Action::Pickup(id)|Action::InteractComponent(id,_) if self.game.special.boxes.contains_key(id)=>{return self.open_box(p,*id,now);},
    Action::Pickup(id)|Action::InteractComponent(id,_) if (1000001u32..=1000007u32).contains(id)=>{eprintln!("WHEEL CLICK id={} action={:?}",id,cmd.action);return Ok(());},
    Action::InteractComponent(_,_)=>return Ok(()),
    Action::SwitchRecycler(id,on)=>{if p.replicas.contains(*id)&&p.player.open_box==Some(*id)&&self.game.special.accessible(&self.game.world,*id,p.player.position)&&self.game.special.switch(*id,*on,now).is_ok(){self.recycler_anim(Some(p),*id,now)?;}return Ok(());},
    Action::SwitchFire(id,on)=>{if p.replicas.contains(*id)&&p.player.open_box==Some(*id)&&self.game.special.accessible(&self.game.world,*id,p.player.position)&&self.game.special.fire(*id,*on,now).is_ok(){self.recycler_anim(Some(p),*id,now)?;}return Ok(());},
    Action::RepairStation(id)=>{if p.replicas.contains(*id)&&self.game.world.get(*id).is_some_and(|e|e.kind.as_ref()=="piece"){if self.structure_hit_at.get(id).is_some_and(|t|now-*t<8.){return Ok(());}let old=p.player.slots.clone();let acc=p.identity.id().to_ascii_uppercase();match self.game.repair_building(&mut p.player,&acc,*id){Ok(())=>{let e=self.game.world.get(*id).ok_or_else(||error("missing repaired piece"))?;let msg=self.wire.piece_health(e)?;p.out.send(vec![msg.clone()],now)?;p.out.send(self.wire.slot_delta(p.player.id,&old,&p.player.slots)?,now)?;for q in self.peers.values().filter(|q|q.initialized&&q.replicas.contains(*id)){let _=q.out.send(vec![msg.clone()],now);}self.capture_extra(now);self.saves.capture(p.identity.id(),&p.player,now)?;},Err(e)=>eprintln!("STRUCT REPAIR REJECT player={} target={} reason={e}",p.player.id,id)}return Ok(());}if p.replicas.contains(*id)&&p.player.open_box==Some(*id)&&self.game.special.accessible(&self.game.world,*id,p.player.position)&&self.game.special.repair(*id,&self.game.catalog).is_ok(){self.box_update(Some(p),*id,now)?;}return Ok(());},
    Action::Keylock(id)=>{let door=self.game.buildings.door(*id).is_some();if p.replicas.contains(*id)&&(self.game.special.accessible(&self.game.world,*id,p.player.position)||self.game.buildings.door_reach(*id,p.player.position)){let old=p.player.slots.clone();let mount=self.game.buildings.lock_visual(*id).or_else(||self.game.special.lock_visual(*id)).is_none();if mount&&!self.game.world.get(*id).is_some_and(|e|self.game.special.can_build(&self.game.world,e.position,&acc)){return Ok(());}let held=if mount&&(0..6).contains(&p.player.selected){let s=24+p.player.selected as u8;p.player.slots.get(&s).filter(|i|matches!(i.name.as_str(),"keylock"|"codelock")).map(|_|s)}else{None};let mut slots=p.player.slots.clone();if let Some(s)=held{slots.retain(|&i,it|i==s||!matches!(it.name.as_str(),"keylock"|"codelock"));}let result=if door{self.game.buildings.keylock(*id,&acc,&mut slots)}else{self.game.special.keylock(*id,&acc,&mut slots)};if result.is_ok(){if let Some(s)=held{match slots.remove(&s){Some(i)=>{p.player.slots.insert(s,i);},None=>{p.player.slots.remove(&s);}}}else{p.player.slots=slots;}}match result{Ok(keypad)=>{self.lock_visual(p,*id,mount,now)?;self.saves.capture(p.identity.id(),&p.player,now)?;self.capture_extra(now);p.out.send(self.wire.slot_delta(p.player.id,&old,&p.player.slots)?,now)?;if p.player.selected>=0&&old.get(&(24+p.player.selected as u8))!=p.player.slots.get(&(24+p.player.selected as u8)){let msg=spawn_wire::weapon_delta(&p.player,&self.visuals).map_err(werr)?;p.out.send(vec![msg.clone()],now)?;for q in self.peers.values(){let _=q.out.send(vec![msg.clone()],now);}}if keypad{p.lock_target=Some(*id);p.out.send(vec![self.wire.rpc(p.player.id,"Oxide.PlayerInteraction$$RpcShowKeypadUI",&[])?],now)?;}else{p.out.send(vec![self.wire.server_chat(p.player.id,"Lock updated")?],now)?;}},Err(e)=>{eprintln!("LOCK reject target={id} player={} reason={e}",p.player.id);p.out.send(vec![self.wire.server_chat(p.player.id,&format!("Замок: {e}"))?],now)?}}}return Ok(());},
    Action::EnterLockCode(code)=>{if now<p.next_code{return Ok(());}p.next_code=now+0.5;if let Some(id)=p.lock_target{let door=self.game.buildings.door(id).is_some();if !p.replicas.contains(id)||!(self.game.special.accessible(&self.game.world,id,p.player.position)||self.game.buildings.door_reach(id,p.player.position)){p.lock_target=None;return Ok(());}let result=if door{self.game.buildings.enter_code(id,&acc,code)}else{self.game.special.enter_code(id,&acc,code)};if result.is_ok(){self.lock_visual(p,id,false,now)?;self.capture_extra(now);p.code_fails=0;p.lock_target=None;p.out.send(vec![self.wire.rpc(p.player.id,"Oxide.PlayerInteraction$$RpcHideKeypadUI",&[])?],now)?;return if door{p.door_after_code=Some((id,now+0.3));Ok(())}else{self.open_box(p,id,now)};}p.code_fails=p.code_fails.saturating_add(1);if p.code_fails>=5{p.next_code=now+10.;p.code_fails=0;}p.out.send(vec![self.wire.server_chat(p.player.id,"Incorrect code")?],now)?;}return Ok(());},
    Action::ExternalDrop(c,i)=>{if let Some(id)=p.player.open_box{if (p.replicas.contains(revoked_state::special::box_world_id(id))||self.game.special.boxes.get(&id).is_some_and(|b|b.panel=="terminal"))&&self.game.special.allowed(id,&acc)&&self.game.special.accessible(&self.game.world,id,p.player.position){let panel=self.game.special.boxes[&id].panel;if panel=="shop"&&!self.game.special.owner(id,&acc){return Ok(());}if let Some((true,slot))=Self::box_slot(panel,c,*i){if self.game.drop_box_slot(&p.player,id,slot,now).is_ok(){self.capture_extra(now);}self.box_delta(p,id,&[slot],now)?;self.remove_empty_container(p,id,now)?;if panel=="cupboard"{self.sync_cupboards(Some(p),now,false);}}}else{p.player.open_box=None;}}return Ok(());},
    Action::ExternalDrag(a,i,b,j)=>{eprintln!("DRAG {a}:{i}->{b}:{j} open={:?}",p.player.open_box);if let Some(id)=p.player.open_box{eprintln!("DRAGCHK repl={} allow={} acc={}",p.replicas.contains(revoked_state::special::box_world_id(id)),self.game.special.allowed(id,&acc),self.game.special.accessible(&self.game.world,id,p.player.position));if (p.replicas.contains(revoked_state::special::box_world_id(id))||self.game.special.boxes.get(&id).is_some_and(|b|b.panel=="terminal"))&&self.game.special.allowed(id,&acc)&&self.game.special.accessible(&self.game.world,id,p.player.position){let panel=self.game.special.boxes[&id].panel;if panel=="shop"&&!self.game.special.owner(id,&acc){return Ok(());}if let (Some(src),Some(dst))=(Self::box_slot(panel,a,*i),Self::box_slot(panel,b,*j)){let old=p.player.slots.clone();let transfer=self.game.special.drag(id,&mut p.player.slots,&self.game.catalog,src,dst);let changed=transfer.is_ok();let mut own=Vec::new();let mut external=Vec::new();for (is_box,slot) in [src,dst]{if is_box{if !external.contains(&slot){external.push(slot);}}else{own.push(self.wire.slot(p.player.id,&p.player.slots,slot)?);}}if let Err(e)=&transfer{if panel=="cupboard"{own.push(self.wire.server_chat(p.player.id,&format!("Шкаф: {e}. Разрешены дерево, камень и металл."))?);}}if changed{self.saves.capture(p.identity.id(),&p.player,now)?;self.capture_extra(now);}p.out.send(own,now)?;self.box_delta(p,id,&external,now)?;if changed{if panel=="cupboard"{self.sync_cupboards(Some(p),now,false);}self.remove_empty_container(p,id,now)?;if let Some(msg)=spawn_wire::armor_delta(p.player.id,&old,&p.player.slots,&self.visuals).map_err(werr)?{self.bot_broadcast(p,vec![msg],now);}if p.player.selected>=0&&old.get(&(24+p.player.selected as u8))!=p.player.slots.get(&(24+p.player.selected as u8)){let msg=spawn_wire::weapon_delta(&p.player,&self.visuals).map_err(werr)?;self.bot_broadcast(p,vec![msg],now);}}}else{eprintln!("LOOT slot mismatch panel={panel} src={a}:{i} dst={b}:{j}");let slots=(0..34).map(|i|self.wire.slot(p.player.id,&p.player.slots,i)).collect::<io::Result<Vec<_>>>()?;p.out.send(slots,now)?;self.box_update(Some(p),id,now)?;}}else{p.player.open_box=None;}}return Ok(());},
    _=>{}
   }
  }
  // Movement cannot mutate inventory or crafting. Keep those allocations and
  // delta scans off the highest-frequency command path.
  if let Action::Move(m)=&cmd.action{
   if !p.initialized{return Ok(());}
   let mut m=m.clone();/*MVLOG*/{static LS:std::sync::atomic::AtomicU8=std::sync::atomic::AtomicU8::new(255);if LS.swap(m.state,std::sync::atomic::Ordering::Relaxed)!=m.state{eprintln!("MVSTATE state={} vel_xz={:.2} vel_y={:.2} dy={:.2}",m.state,(m.velocity[0].powi(2)+m.velocity[2].powi(2)).sqrt(),m.velocity[1],m.position[1]-p.player.position[1]);}}
   if p.motion.active()&&self.is_dev(p.identity.id())&&!p.ac_normal{let lift=if p.motion.flying(){(-m.velocity[1]*0.05).clamp(0.,6.)}else{0.};if let Ok(mut pos)=self.game.dev_motion(&mut p.player,&mut m,p.motion,now){pos[1]+=lift;let msg=self.wire.rpc(p.player.id,"Oxide.PlayerManager$$RpcForcePosition",&[wire::Value::Floats(pos.map(|v|v as f32).to_vec())])?;p.out.send(vec![msg],now)?;if !p.invisible{p.pending_move=Some(m);}}else{p.out.send(vec![self.wire.force_position(&p.player)?],now)?;}return Ok(());}
   {let it=p.player.slots.get(&(24+p.player.selected.max(0) as u8)).map(|i|i.name.as_str().to_string()).unwrap_or_default();Self::rec_mv(p.player.id,now,&m,p.player.look,&it);}match self.game.dispatch(&mut p.player,cmd,motion_now){
    Ok(Outcome::Moved)=>{m.position=p.player.position;m.yaw=m.yaw.rem_euclid(360.);if !p.invisible{p.pending_move=Some(m);}},
    Err(e)=>{let reason=match e.to_string().as_str(){"strict speed budget"|"sustained speed"=>Some("speed"),"jump height"=>Some("jump"),"unsupported ascent"|"unsupported hover"=>Some("flight"),"static map obstacle"=>Some("wallhack"),"native construction obstacle"=>Some("construction"),_=>None};if let Some(reason)=reason{if now-motion_now<=0.15&&p.ac_evidence.record(now,reason){let text=network_wire::server_notice(&format!("AntiCheat: {reason}"));let msg=self.wire.rpc(p.player.id,"Oxide.PlayerManager$$TargetKick",&[wire::Value::String(Some(text))])?;let _=p.out.send(vec![msg],now);p.kick_at=Some(now+0.4);eprintln!("AC KICK player={} reason={reason}",p.player.id);return Ok(());}}if now-p.last_move_log>=1.{eprintln!("MOVE ROLLBACK player={} reason={e} old={:?} new={:?} state={}",p.player.id,p.player.position,m.position,m.state);p.last_move_log=now;}if now-p.last_correction>=0.1{p.out.send(vec![self.wire.force_position(&p.player)?],now)?;p.last_correction=now;}},
    Ok(_)=>return Err(error("unexpected move outcome")),
   }return Ok(());
  }
  if let Some((anchor,until))=p.login_anchor{if now>=until{p.login_anchor=None;}else if let Action::Move(m)=&cmd.action{let dist=(m.position[0]-anchor[0]).hypot(m.position[2]-anchor[2]);if dist>2.5{p.login_anchor=None;}else if m.position[1]<anchor[1]-0.5{self.game.teleport(&mut p.player,anchor,now)?;p.pending_move=None;if now-p.last_correction>0.25{p.out.send(vec![self.wire.force_position(&p.player)?],now)?;p.last_correction=now;}return Ok(());}}}
  if let Action::Look(_)=&cmd.action{
   if self.game.dispatch(&mut p.player,cmd,now).is_ok()&&!p.invisible{p.pending_look=true;}return Ok(());
  }
  if let Action::Pickup(id)|Action::Harvest(id)=&cmd.action{if !p.replicas.contains(*id){if self.game.world.get(*id).is_some_and(|e|e.kind.as_ref()=="piece"||self.game.special.owned_deployable(*id)){eprintln!("STRUCT REJECT player={} target={} reason=not_visible",p.player.id,id);}return Ok(());}}
  if let Action::Harvest(target)=cmd.action{if self.game.world.get(target).is_some_and(|e|e.kind.as_ref()=="piece"||self.game.special.owned_deployable(target)){
   if !p.initialized||p.mounted.is_some()||self.zones.safe(p.player.position)||self.game.world.get(target).is_some_and(|e|self.zones.safe(e.position)){return Ok(());}
   let old=p.player.slots.clone();let before=self.game.world.get(target).cloned();match self.game.hit_structure(&mut p.player,target,now){Ok(dead)=>{if dead{self.structure_hit_at.remove(&target);}else{self.structure_hit_at.insert(target,now);}let packet=if let Some(e)=self.game.world.get(target){self.wire.piece_health(e).ok()}else if dead{before.as_ref().filter(|e|e.kind.as_ref()!="piece").and_then(|e|self.wire.piece_death(e).ok())}else{None};if let Some(packet)=packet{for q in std::iter::once(&*p).chain(self.peers.values()).filter(|q|q.initialized&&q.replicas.contains(target)){let _=q.out.send(vec![packet.clone()],now);}}if dead{if p.player.open_box==Some(target){p.player.open_box=None;}for q in self.peers.values_mut(){if q.player.open_box==Some(target){q.player.open_box=None;}}self.next_cup_sync=0.;}p.out.send(self.wire.slot_delta(p.player.id,&old,&p.player.slots)?,now)?;self.saves.capture(p.identity.id(),&p.player,now)?;self.capture_extra(now);eprintln!("STRUCT HIT player={} target={} hp={:?}",p.player.id,target,self.game.world.get(target).map(|e|e.health));},Err(e)=>{eprintln!("STRUCT REJECT player={} target={} reason={e}",p.player.id,target);}}return Ok(());
  }}
  let harvested=if let Action::Harvest(id)=&cmd.action{Some(*id)}else{None};
  let old=p.player.slots.clone();let old_jobs=p.player.queue.jobs().clone();
  let was_inv=matches!(cmd.action,Action::Drag(..)|Action::Split(..));let outcome=match self.game.dispatch(&mut p.player,cmd,now){Ok(x)=>x,Err(e)=>{if was_inv{let slots=(0..34).map(|i|self.wire.slot(p.player.id,&p.player.slots,i)).collect::<io::Result<Vec<_>>>()?;p.out.send(slots,now)?;}if let Some(id)=harvested{eprintln!("HARVEST REJECT player={} target={} reason={e}",p.player.id,id);}return Ok(());}};
  if outcome==Outcome::Ready&&!p.initialized{let mut initial=self.wire.initialize_named(&p.player,&self.name,self.capacity as u32)?;initial.push(self.wire.purchased_items(&p.player,&self.game.catalog)?);initial.push(self.wire.game_time(p.player.id,self.clock.hour(now))?);
   if !p.player.queue.jobs().is_empty(){initial.extend(network_wire::craft_sync(&p.player)?);}
   if self.team_sync{initial.push(self.wire.team_data(p.player.id,self.teams.get(&p.identity.id().to_ascii_uppercase()))?);}p.out.send(initial,now)?;p.initialized=true;p.ready_at=None;let mut pending=std::mem::take(&mut p.deferred_chat);p.deferred_chat_bytes=0;while let Some((seq,sender,shown))=pending.pop_front(){let msg=self.wire.chat(p.player.id,&sender,&shown)?;eprintln!("CHAT_FLUSH seq={seq} recipient={} packet={:016x}",p.player.id,chat_fingerprint(&msg));p.out.send(vec![msg],now)?;}p.health_refresh=Some(now+1.);if self.social{self.history.enqueue(&p.identity,now);}if p.player.health<=0.{self.game_over(p,now)?;}}
  let mut own=self.wire.slot_delta(p.player.id,&old,&p.player.slots)?;
  if network_wire::changed_jobs(&old_jobs,p.player.queue.jobs()){own.extend(network_wire::craft_sync(&p.player)?);}
  // No equip echo: original Unity client loops on an echoed CmdEquipItem.
  if matches!(outcome,Outcome::Blueprints|Outcome::Researched){own.push(self.wire.blueprints(&p.player)?);own.push(self.wire.purchased_items(&p.player,&self.game.catalog)?);}
  if let Some((key,item,amount))=match &outcome{
   Outcome::Dropped{item,amount,..}=>Some(("Oxide.PlayerInventory$$TargetDroppedNotice",item,*amount)),
   Outcome::PickedUp{item,amount}|Outcome::Harvest{item,amount,..} if *amount>0=>Some(("Oxide.PlayerInventory$$TargetPickupNotice",item,*amount)),_=>None}{
   if let Some(def)=self.game.catalog.items.get(item){own.push(self.wire.rpc(p.player.id,key,&[wire::Value::I(def.id.into()),wire::Value::I(amount.into())])?);}}
  if matches!(outcome,Outcome::Harvest{depleted:true,..}){if let Some(id)=harvested{if let Some(e)=self.game.world.get(id){let animation=self.wire.resource_destroy(e,p.player.position)?;own.push(animation.clone());for q in self.peers.values().filter(|q|q.initialized&&q.replicas.contains(id)){let _=q.out.send(vec![animation.clone()],now);}}}}
  if let Outcome::Consumed(ref name)=outcome{if !matches!(name.as_str(),"medkit"|"large.medkit"|"bandage"|"syringe"){own.push(self.wire.vitals(&p.player)?);}own.push(self.wire.health(&p.player)?);p.health_refresh=Some(now+0.25);self.saves.capture(p.identity.id(),&p.player,now)?;eprintln!("HEAL HP player={} item={} health={:.1}",p.player.id,name,p.player.health);let msg=self.wire.rpc(p.player.id,"Oxide.PlayerInventory$$RpcConsumeSound",&[wire::Value::String(Some(name.clone()))])?;own.push(msg.clone());for q in self.peers.values().filter(|q|q.initialized){let _=q.out.send(vec![msg.clone()],now);}}
  {let notes=self.game.take_harvest(p.player.id);for (nm,am) in notes{eprintln!("NOTE1 {} {}",nm,am);if let Some(def)=self.game.catalog.items.get(&nm){own.push(self.wire.rpc(p.player.id,"Oxide.PlayerInventory$$TargetPickupNotice",&[wire::Value::I(def.id.into()),wire::Value::I(am.into())])?);}}}if let Outcome::Animal{entity,died}=outcome{if let Some(e)=self.game.world.get(entity){let packets=if died{vec![self.wire.animal_anim(e,false)?,self.wire.animal_death(e)?]}else if !e.animal_dead{vec![self.wire.animal_health(e)?]}else{vec![]};own.extend(packets.clone());for q in self.peers.values().filter(|q|q.initialized&&q.replicas.contains(entity)){let _=q.out.send(packets.clone(),now);}}}
  if let Outcome::Barrel{entity,..}=outcome{if let Some(e)=self.game.world.get(entity){let packets=self.wire.barrel_state(e)?;own.extend(packets.clone());for q in self.peers.values().filter(|q|q.initialized&&q.replicas.contains(entity)){let _=q.out.send(packets.clone(),now);}}}
  if let Some(msg)=spawn_wire::armor_delta(p.player.id,&old,&p.player.slots,&self.visuals).map_err(werr)?{own.push(msg.clone());for q in self.peers.values().filter(|q|q.initialized){let _=q.out.send(vec![msg.clone()],now);}}
  p.out.send(own,now)?;
  if outcome==Outcome::Equipped|| (p.player.selected>=0&&old.get(&(24+p.player.selected as u8)).map(|i|(&i.name,i.skin))!=p.player.slots.get(&(24+p.player.selected as u8)).map(|i|(&i.name,i.skin))){let msg=spawn_wire::weapon_delta(&p.player,&self.visuals).map_err(werr)?;let _=p.out.send(vec![msg.clone()],now);for other in self.peers.values(){let _=other.out.send(vec![msg.clone()],now);}}
  Ok(())
 }
 fn capture_active(&mut self,now:f64){
  for p in self.peers.values().filter(|p|p.initialized){
   if self.saves.capture(p.identity.id(),&p.player,now).is_err(){eprintln!("isolated player snapshot failed");}
  }
  if self.extra_dirty||(now>=self.next_extra_full&&(!self.peers.is_empty()||self.saves.extra().is_some())){self.next_extra_full=now+30.;self.snapshot_extra(now);}
 }
 fn sync_player_scope(&mut self,now:f64){
  let eligible:Vec<_>=self.peers.values().filter(|q|q.initialized&&!q.invisible&&q.respawn_at.is_none()&&q.kick_at.is_none()).map(|q|(q.player.id,q.player.position)).collect();
  let observers:Vec<_>=self.peers.values().filter(|q|q.initialized&&q.respawn_at.is_none()).map(|q|q.player.id).collect();
  for id in observers{
   let p=&self.peers[&id];let next=player_scope(id,p.player.position,&eligible,&p.remote_players);
   if next==p.remote_players{continue;}
   let retired:Vec<_>=p.remote_players.difference(&next).copied().collect();
   let mut batch:Vec<_>=retired.iter().map(|&n|network_wire::remove(n,true)).collect();
   let mut admitted=p.remote_players.intersection(&next).copied().collect::<BTreeSet<_>>();
   for &n in next.difference(&p.remote_players){let q=&self.peers[&n];
    let Ok(spawn)=spawn_wire::spawn_message(&q.player,q.identity.id(),&self.display_name(q.identity.id(),q.identity.name(),q.ac_normal),false,&self.visuals)else{continue;};
    batch.push(spawn);if let Ok(look)=self.wire.rpc(n,"Oxide.PlayerManager$$RpcSetLookAngle",&[wire::Value::Float(q.player.look)]){batch.push(look);}
    admitted.insert(n);
   }
   if p.out.send(batch,now).is_ok(){self.peers.get_mut(&id).unwrap().remote_players=admitted;for n in retired{if let Some(q)=self.peers.get_mut(&n){q.seat_viewers.remove(&id);}}}
  }
  // A vehicle may be spawned after its driver; send only the observer state
  // once both identities exist, and track that observer for the exit update.
  let mounted:Vec<_>=self.peers.values().filter_map(|q|q.mounted.map(|v|(q.player.id,v))).collect();
  for (driver,vehicle) in mounted{
   let viewers:Vec<_>=self.peers.values().filter(|p|p.initialized&&p.respawn_at.is_none()&&p.remote_players.contains(&driver)&&p.replicas.contains(vehicle)).map(|p|p.player.id).collect();
   let viewers:BTreeSet<_>=viewers.into_iter().collect();
   if let Some(q)=self.peers.get_mut(&driver){q.seat_viewers.retain(|id|viewers.contains(id));}
   let Ok(state)=self.wire.seat_state(driver,Some(vehicle))else{continue;};
   let added:Vec<_>=viewers.difference(&self.peers[&driver].seat_viewers).copied().filter(|id|self.peers[id].out.send(vec![state.clone()],now).is_ok()).collect();
   self.peers.get_mut(&driver).unwrap().seat_viewers.extend(added);
  }
 }
 fn relay_moves(&mut self,now:f64){self.bots_brain(now);
  self.sync_player_scope(now);
  let mut updates=Vec::new();let mut aims=Vec::new();for p in self.peers.values_mut(){let m=p.pending_move.take();let aim=p.pending_aim.take();if !p.initialized||p.invisible||p.player.health<=0.||p.respawn_at.is_some(){p.pending_look=false;p.look_refresh_at=-1.;continue;}let pos=p.player.position;let id=p.player.id;
   if let Some(m)=m{if let Ok(packet)=self.wire.moved(id,&m){updates.push((id,pos,packet));}}
   if let Some(a)=aim{if let Ok(packet)=self.wire.rpc(id,"PlayerWeapon$$RpcSetAim",&[wire::Value::Bool(a)]){aims.push((id,pos,packet));}}
   let dirty=std::mem::take(&mut p.pending_look);if dirty||(p.look_refresh_at>=0.&&now>=p.look_refresh_at){if let Ok(msg)=self.wire.rpc(id,"Oxide.PlayerManager$$RpcSetLookAngle",&[wire::Value::Float(p.player.look)]){updates.push((id,pos,msg));}p.look_refresh_at=if dirty{now+0.5}else{-1.};}}
  for p in self.peers.values().filter(|p|p.initialized&&p.respawn_at.is_none()){let near=|id:u32,pos:[f64;3]|p.remote_players.contains(&id)&&relay_near(pos,p.player.position);let msgs=aims.iter().filter(|(id,pos,_)|near(*id,*pos)).map(|(_,_,m)|m.clone()).collect();let _=p.out.send(msgs,now);if !updates.is_empty(){if p.out.pending.load(Ordering::Acquire)<OPTIONAL_BACKLOG&&p.out.bytes.load(Ordering::Acquire)<OPTIONAL_PENDING_BYTES{let msgs=updates.iter().filter(|(id,pos,_)|near(*id,*pos)).map(|(_,_,m)|m.clone()).collect();p.out.send_optional(msgs,now);}else{p.out.skipped.fetch_add(1,Ordering::Relaxed);}}}
 }

 fn backpack_tick(&mut self,now:f64){
  if now<self.next_bag_sync{return;}self.next_bag_sync=now+1.;
  let ids:Vec<_>=self.game.special.boxes.iter().filter_map(|(&id,b)|(b.panel=="playerloot").then_some(id)).collect();let mut moved=false;
  for &id in &ids{let Some(e)=self.game.world.get(id)else{continue;};let old=e.position;let Some(pos)=self.game.backpack_anchor(old)else{continue;};if (pos[1]-old[1]).abs()>0.08&&self.game.world.relocate(id,pos).is_ok(){moved=true;}}
  if moved{self.capture_extra(now);}
  let packets:Vec<_>=ids.into_iter().take(0).filter_map(|id|{/*BAG_NOTP*/let e=self.game.world.get(id)?;let pp=e.position;{let mut m=LAST_BAG.lock().unwrap_or_else(|x|x.into_inner());if m.get(&id)==Some(&pp){return None;}m.insert(id,pp);}Some((id,e.position,self.wire.backpack_position(e).ok()?))}).collect();
  for q in self.peers.values().filter(|q|q.initialized&&q.respawn_at.is_none()){
   let mut near:Vec<_>=packets.iter().filter(|(id,pos,_)|q.replicas.contains(*id)&&wildlife_distance2(*pos,q.player.position)<=45.*45.).collect();near.sort_unstable_by(|a,b|wildlife_distance2(a.1,q.player.position).total_cmp(&wildlife_distance2(b.1,q.player.position)).then(a.0.cmp(&b.0)));
   q.out.send_optional(near.into_iter().take(32).map(|(_,_,msg)|msg.clone()).collect(),now);
  }
 }
 fn vehicle_tick(&mut self,now:f64){/*HELIREST*/thread_local!{static HELIR:std::cell::RefCell<(std::collections::HashMap<u32,([f64;3],u32)>,std::collections::HashMap<u32,f64>,std::collections::HashSet<u32>)>=std::cell::RefCell::new((Default::default(),Default::default(),Default::default()));}let ids:Vec<_>=self.game.special.boxes.keys().copied().filter(|id|self.game.special.parked(*id)).collect();for id in ids{if self.peers.values().any(|q|q.mounted==Some(id)&&q.player.health>0.){/*HELIREST*/if let Some(e)=self.game.world.get(id){let p=e.position;HELIR.with(|c|{let mut m=c.borrow_mut();let n=match m.0.get(&id){Some(&(lp,n)) if (lp[1]-p[1]).abs()<0.01&&((lp[0]-p[0]).powi(2)+(lp[2]-p[2]).powi(2)).sqrt()<0.02=>n+1,_=>0};m.0.insert(id,(p,n));m.1.remove(&id);m.2.insert(id);});}self.vehicle_falls.remove(&id);continue;}let Some(e)=self.game.world.get(id)else{self.vehicle_falls.remove(&id);continue;};let p=e.position;let Some(mut ground)=self.game.physics_floor(p)else{continue;};ground+=if e.kind.as_ref()=="copter"{0.18}else{0.05};/*HELIAIR*/let air=e.kind.as_ref()=="copter"&&self.game.physics_floor(p).is_some_and(|g|p[1]-g>1.0);if air&&!self.vehicle_falls.contains_key(&id){eprintln!("HELIAIR drop id={} y={:.2}",id,p[1]);}/*HELIREST*/if e.kind.as_ref()=="copter"&&!air{let fall=self.vehicle_falls.contains_key(&id);let rest=HELIR.with(|c|{let mut m=c.borrow_mut();if m.2.insert(id)&&!fall{m.1.insert(id,p[1]);return true;}if let Some(ry)=m.1.get(&id).copied(){if (ry-p[1]).abs()<0.05{return true;}m.1.remove(&id);}if let Some((lp,n))=m.0.remove(&id){if n>=10&&(lp[1]-p[1]).abs()<0.05{eprintln!("HELIREST rest id={} y={:.2}",id,p[1]);m.1.insert(id,p[1]);return true;}}false});if rest{self.vehicle_falls.remove(&id);continue;}}/*HELISMART*/if e.kind.as_ref()=="copter"&&!air{
thread_local!{static HS:std::cell::RefCell<(std::collections::HashMap<u32,(u32,f64)>,std::collections::HashMap<u32,f64>)>=std::cell::RefCell::new((std::collections::HashMap::new(),std::collections::HashMap::new()));}
let active=self.vehicle_falls.contains_key(&id);
if HS.with(|c|c.borrow().1.get(&id).map_or(false,|y|(y-p[1]).abs()<0.05)){continue;}
if !active{HS.with(|c|{c.borrow_mut().0.remove(&id);});}
else{
let near=self.peers.values().filter(|q|q.initialized&&q.mounted.is_none()).map(|q|q.player.position).find(|u|((u[0]-p[0]).powi(2)+(u[2]-p[2]).powi(2)).sqrt()<8.&&(u[1]-p[1]).abs()<6.);
if let Some(u)=near{
let (n,y0)=HS.with(|c|c.borrow().0.get(&id).copied()).unwrap_or((0,u[1]));
if n<8{HS.with(|c|{c.borrow_mut().0.insert(id,(n+1,y0));});continue;}
if u[1]>=y0-0.4{HS.with(|c|{let mut m=c.borrow_mut();m.0.remove(&id);m.1.insert(id,p[1]);});self.vehicle_falls.remove(&id);continue;}
}
}
}
/*HELIROOF*/let ground=if e.kind.as_ref()=="copter"{self.game.physics_floor([p[0],p[1]-0.35,p[2]]).map(|h|h+0.18).filter(|h|*h<=p[1]+0.5).map_or(ground,|h|h.max(ground))}else{ground};let active=self.vehicle_falls.contains_key(&id);if !active&&(p[1]-ground).abs()<=0.02{continue;}/*HELILEVEL*/if e.kind.as_ref()=="copter"&&e.rot.is_some_and(|r|r[0].abs()>1e-3||r[2].abs()>1e-3){let a=e.yaw.to_radians()/2.;eprintln!("HELILEVEL id={}",id);let _=self.game.world.orient(id,[0.,a.sin(),0.,a.cos()]);}/*HELIDBG*/eprintln!("HELI y={:.2} ground={:.2}",p[1],ground);let (y,vy)=revoked_state::vehicle::fall_step(p[1],ground,self.vehicle_falls.get(&id).copied().unwrap_or(0.),0.1);if y<=ground{self.vehicle_falls.remove(&id);}else{self.vehicle_falls.insert(id,vy);}if self.game.world.relocate(id,[p[0],y,p[2]]).is_err(){continue;}let e=self.game.world.get(id).unwrap();let msg=revoked_state::vehicle::parked_packet(e,self.vehicle_rpcs.get(&id).copied(),vy);for q in self.peers.values().filter(|q|q.initialized&&q.replicas.contains(id)){let _=q.out.send(vec![msg.clone()],now);}}}
 fn finish_respawns(&mut self,now:f64){let ids:Vec<_>=self.peers.iter().filter(|(_,p)|p.respawn_at.is_some_and(|t|now>=t)).map(|(&id,_)|id).collect();for id in ids{let result=(||->io::Result<()>{let p=self.peers.get(&id).ok_or_else(||error("missing respawn peer"))?;let start=wire::message("Mirror.ObjectSpawnStartedMessage",&[]);let finish=wire::message("Mirror.ObjectSpawnFinishedMessage",&[]);let own=spawn_wire::spawn_message(&p.player,p.identity.id(),&self.display_name(p.identity.id(),p.identity.name(),p.ac_normal),true,&self.visuals).map_err(werr)?;let mut batch=vec![start,network_wire::scene_object()?];batch.extend(self.wire.lucky_spawns().iter().cloned());batch.push(own);batch.push(finish);p.out.send(batch,now)?;Ok(())})();if result.is_ok(){if let Some(p)=self.peers.get_mut(&id){p.respawn_at=None;p.ready_at=Some(now+1.5);}}else{self.disconnect(id,now);}}}
 // Coordinate RPCs go only to clients which already have this entity.
 fn wildlife_tick(&mut self,now:f64){
  if !self.wildlife_motion{return;}
  let players:Vec<_>=self.peers.values().filter(|p|p.initialized&&p.player.health>0.&&p.respawn_at.is_none()).map(|p|p.player.position).collect();
  let targets:Vec<_>=self.peers.values().filter(|p|p.initialized&&p.player.health>0.&&p.respawn_at.is_none()&&!p.invisible&&p.mounted.is_none()&&!self.zones.safe(p.player.position)).map(|p|p.player.position).collect();
  let changed=self.game.patrol_animals_with_targets(&players,&targets,now);
  if now<self.wildlife_next_send{return;}
  self.wildlife_next_send=now+WILDLIFE_SEND_INTERVAL;
  let next:BTreeMap<_,_>=changed.into_iter().collect();let refresh=now>=self.wildlife_anim_refresh;
  if refresh{self.wildlife_anim_refresh=now+2.;}
  let mut updates=Vec::new();
  for (&id,&moving) in &next{if let Some(e)=self.game.world.get(id){let transition=self.wildlife_states.get(&id)!=Some(&moving);if let Ok(packet)=self.wire.animal_transform(e){let anim=if refresh||transition{self.wire.animal_anim(e,moving).ok()}else{None};updates.push((id,e.position,packet,anim));}}}
  for (&id,&moving) in &self.wildlife_states{if moving&&!next.contains_key(&id){if let Some(e)=self.game.world.get(id).filter(|e|!e.animal_dead){if let Ok(packet)=self.wire.animal_transform(e){updates.push((id,e.position,packet,self.wire.animal_anim(e,false).ok()));}}}}
  self.wildlife_states=next;
  for p in self.peers.values().filter(|p|p.initialized&&p.respawn_at.is_none()){
   let mut nearby:Vec<_>=updates.iter().filter(|(id,pos,_,_)|p.replicas.contains(*id)&&wildlife_distance2(*pos,p.player.position)<=65.*65.).collect();
   nearby.sort_unstable_by(|a,b|wildlife_distance2(a.1,p.player.position).total_cmp(&wildlife_distance2(b.1,p.player.position)).then(a.0.cmp(&b.0)));
   let mut msgs=Vec::new();let nearest=nearby.len().min(WILDLIFE_PEER_LIMIT/2);let remaining=nearby.len()-nearest;let tail=if remaining==0{0}else{((now/WILDLIFE_SEND_INTERVAL).floor() as usize).wrapping_mul(WILDLIFE_PEER_LIMIT-nearest)%remaining};for (_,_,packet,anim) in nearby[..nearest].iter().copied().chain((0..remaining.min(WILDLIFE_PEER_LIMIT-nearest)).map(|i|nearby[nearest+(tail+i)%remaining])){msgs.push(packet.clone());if let Some(anim)=anim{msgs.push(anim.clone());}}
   p.out.send_optional(msgs,now);
  }
 }
 fn tick(&mut self,now:f64){self.tick_turrets(now);self.bots_tick(now);self.lucky_tick(now);
  self.tick_world_rockets(now);self.structure_hit_at.retain(|_,t|now-*t<8.);
  self.finish_respawns(now);
  let mut environmental_deaths=Vec::new();for (&id,p) in &mut self.peers{if !p.initialized||p.respawn_at.is_some()||p.player.health<=0.{continue;}let mut messages=Vec::new();let safe=self.zones.safe(p.player.position);/*WBPLATE*/{static WB:std::sync::Mutex<Vec<(u32,bool)>>=std::sync::Mutex::new(Vec::new());let pw=p.player.position;let nb=self.game.world.iter().any(|e|e.kind.as_ref()=="workbench"&&{let d=[e.position[0]-pw[0],e.position[1]-pw[1],e.position[2]-pw[2]];d[0]*d[0]+d[1]*d[1]+d[2]*d[2]<2.25});let mut g=WB.lock().unwrap();let i=match g.iter().position(|e|e.0==id){Some(i)=>i,None=>{g.push((id,false));g.len()-1}};if g[i].1!=nb{g[i].1=nb;eprintln!("WBPLATE id={} near={}",id,nb);if let Ok(m)=self.wire.crafter_boost(id,if nb{2.}else{1.}){messages.push(m);}}}if p.safe_sig!=Some(safe){if let Ok(m)=self.wire.safe_zone(p.player.id,safe){messages.push(m);p.safe_sig=Some(safe);eprintln!("ZONE SAFE player={id} active={safe}");}}
   {let tgt=if p.god||self.zones.safe(p.player.position){0.}else{revoked_state::pvp::snow_depth(p.player.position[0],p.player.position[2])*(1.-revoked_state::pvp::cold_apk(&p.player)/1.5).clamp(0.,1.)};if p.initialized{if let Some(c)=revoked_state::pvp::cold_step(&format!("{}",p.player.id),tgt,now){let level=if p.god{0.}else{self.zones.radiation(p.player.position)};if let Ok(m)=self.wire.rpc(p.player.id,"Oxide.PlayerVitals$$RpcSetMetabolism",&[wire::Value::Float(20.-40.*c),wire::Value::Float(level),wire::Value::Float(p.rad_poison)]){messages.push(m);}}}}if now>=p.next_zone{/*RAD3*/{let h=p.player.health;if h<p.hp_prev-0.01{p.hp_calm=now+10.;}let rg:f32=0.1;if p.initialized&&!p.god&&h>0.&&h<100.&&now>=p.hp_calm{p.player.health=(h+rg).min(100.);if let Ok(m)=self.wire.health(&p.player){messages.push(m);}}p.hp_prev=p.player.health;}if !p.god{let ob=(p.player.hunger as i32,p.player.thirst as i32);p.player.hunger=(p.player.hunger-0.025).max(0.);p.player.thirst=(p.player.thirst-0.035).max(0.);let hp0=p.player.health;if p.player.hunger<=0.||p.player.thirst<=0.{p.player.health=(p.player.health-1.).max(0.);}if (p.player.hunger as i32,p.player.thirst as i32)!=ob||p.player.health!=hp0{if let Ok(m)=self.wire.vitals(&p.player){messages.push(m);}if let Ok(m)=self.wire.health(&p.player){messages.push(m);}}if !safe{let pos=p.player.position;let mut bite=0f32;for e in self.game.world.iter(){if e.kind.as_ref()=="animal"&&!e.animal_dead{let dx=e.position[0]-pos[0];let dz=e.position[2]-pos[2];if dx*dx+dz*dz<=3.2*3.2&&(e.position[1]-pos[1]).abs()<3.{let pf:&str=&e.prefab;let d:f32=if pf.contains("bear"){25.}else if pf.contains("boar"){12.}else{0.};if d>0.{bite+=d;if let Ok(m)=self.wire.animal_attack_anim(e){messages.push(m);}}}}}if bite>0.{p.player.health=(p.player.health-bite).max(0.);if let Ok(m)=self.wire.health(&p.player){messages.push(m);}}}}let (armor,rad,cold)=revoked_state::pvp::protection(&p.player);let sig=(armor,rad.to_bits(),cold.to_bits());if p.protection_sig!=Some(sig){if let Ok(m)=self.wire.protection(&p.player){messages.push(m);p.protection_sig=Some(sig);}}}if now>=p.next_zone{p.next_zone=now+1.;let (armor,rad,_cold)=revoked_state::pvp::protection(&p.player);let level=if p.god{0.}else{self.zones.radiation(p.player.position)};if (p.player.position[0]-1011.8).hypot(p.player.position[2]-414.2)<60.{eprintln!("RAD1 lvl={} poison={} god={} pos={:?}",level,p.rad_poison,p.god,p.player.position);}p.rad_poison=revoked_state::pvp::radiation_step(p.rad_poison,level,rad);/*GEIGER*/let level=level*(1.-rad.clamp(0.,100.)/100.);/*COLDDMG*/let snow=std::env::var("REVOKED_COLD_FORCE").is_ok()||revoked_state::pvp::snowy(p.player.position[0],p.player.position[2]);let deficit:f32=if snow&&!safe&&!p.god{(1.-revoked_state::pvp::cold_apk(&p.player)/1.5).clamp(0.,1.)}else{0.};/*COLD2*/let cur=revoked_state::pvp::cold_get(&format!("{}",p.player.id));let (deficit,cdt,cdps):(f32,f32,f32)=(cur,1.,0.3);/*COLD3*/let temp:f32=20.-40.*cur;{use std::io::Write;if let Ok(mut f)=std::fs::OpenOptions::new().create(true).append(true).open("/tmp/cold.log"){let _=writeln!(f,"COLDLOG id={} snow={} safe={} god={} apk={:.2} def={:.2} temp={:.1} hp={:.1} x={:.0} z={:.0}",id,snow,safe,p.god,revoked_state::pvp::cold_apk(&p.player),deficit,temp,p.player.health,p.player.position[0],p.player.position[2]);}}if !p.god&&deficit>=0.5&&revoked_state::pvp::cold_hit(&format!("{}",p.player.id),now){/*COLD4*/p.player.health=(p.player.health-2.).max(0.);if let Ok(m)=self.wire.health(&p.player){messages.push(m);}let _=self.saves.capture(p.identity.id(),&p.player,now);}let rs=(level.to_bits(),p.rad_poison.to_bits()^temp.to_bits().rotate_left(7));if p.rad_sig!=Some(rs){if let Ok(m)=self.wire.rpc(p.player.id,"Oxide.PlayerVitals$$RpcSetMetabolism",&[wire::Value::Float(temp),wire::Value::Float(level),wire::Value::Float(p.rad_poison)]){messages.push(m);p.rad_sig=Some(rs);}}if !p.god&&p.rad_poison>0.{p.player.health=(p.player.health-p.rad_poison*0.06).max(0.);if let Ok(m)=self.wire.health(&p.player){messages.push(m);}let _=self.saves.capture(p.identity.id(),&p.player,now);}}
   let hp=p.player.health;if self.game.landed(&mut p.player,now){if p.god||p.motion.active()||p.mounted.is_some(){p.player.health=hp;}else{if let Ok(m)=self.wire.health(&p.player){messages.push(m);}eprintln!("FALL HP player={id} hp={:.1}",p.player.health);let _=self.saves.capture(p.identity.id(),&p.player,now);}}
   let _=p.out.send(messages,now);if p.player.health<=0.{environmental_deaths.push(id);}}
  for id in environmental_deaths{if let Some(mut p)=self.peers.remove(&id){let _=self.game_over(&mut p,now);self.peers.insert(id,p);}}

  let fallback:Vec<_>=self.peers.iter().filter(|(_,p)|!p.initialized&&p.ready_at.is_some_and(|t|now>=t)).map(|(&id,_)|id).collect();
  for id in fallback{let _=self.dispatch(id,Command{owner:id,action:Action::Ready},now);}
  let doors:Vec<_>=self.peers.iter().filter_map(|(&id,p)|p.door_after_code.filter(|(_,t)|now>=*t).map(|(door,_)|(id,door))).collect();
  for (id,door) in doors{if let Some(mut p)=self.peers.remove(&id){p.door_after_code=None;if p.initialized&&p.player.health>0.&&p.respawn_at.is_none(){let _=self.door_interact(&mut p,door,now);}self.peers.insert(id,p);}}
  for p in self.peers.values_mut(){if p.bag_notice_at.is_some_and(|t|now>=t){p.bag_notice_at=None;if p.initialized&&p.player.health<=0.&&p.respawn_at.is_none(){let bags=self.game.special.sleeping_bags(&self.game.world,&p.identity.id().to_ascii_uppercase());if let Ok(msg)=self.wire.sleeping_bags(p.player.id,&bags){let _=p.out.send(vec![msg],now);}}}}
  let kicked:Vec<_>=self.peers.iter().filter(|(_,p)|p.kick_at.is_some_and(|t|now>=t)).map(|(&id,_)|id).collect();for id in kicked{self.disconnect(id,now);}
  if now>=self.next_clock{self.sync_clock(None,now);self.next_clock=now+3.;}
  let online=self.peers.values().any(|p|p.initialized);if let Some(event)=self.night_poll.tick(self.clock.hour(now),now,online){let notice=match event{revoked_state::game_clock::PollEvent::Start=>"Ночь. Делаем день? + да, - нет. Голосование 30 с".into(),revoked_state::game_clock::PollEvent::Result(yes,no)=>{if yes>no{self.clock.set(8.,now);self.sync_clock(None,now);}format!("Итог: + {yes} / - {no}. {}",if yes>no{"Делаем день!"}else{"Остаётся ночь."})}};for q in self.peers.values().filter(|p|p.initialized){if let Ok(m)=self.wire.server_chat(q.player.id,&notice){let _=q.out.send(vec![m],now);}}}
  let mut dropped=false;for p in self.peers.values_mut().filter(|p|p.initialized&&p.player.health<=0.&&(!p.player.slots.is_empty()||!p.player.queue.jobs().is_empty())){let old=p.player.slots.clone();if self.game.drop_dead_loot(&mut p.player,p.identity.name(),now).is_ok(){let _=self.saves.capture(p.identity.id(),&p.player,now);if let Ok(mut msgs)=self.wire.slot_delta(p.player.id,&old,&p.player.slots){if let Ok(sync)=network_wire::craft_sync(&p.player){msgs.extend(sync);}let _=p.out.send(msgs,now);}dropped=true;}}if dropped{self.capture_extra(now);}
  self.game.animal_tick(now);


  for id in self.peers.values().filter_map(|p|p.player.open_box.filter(|id|self.game.special.accessible(&self.game.world,*id,p.player.position))).collect::<Vec<_>>(){if self.game.special.boxes.get(&id).is_some_and(|b|b.panel=="playerloot")&&self.game.world.get(id).and_then(|e|e.expiry_ms()).is_some_and(|t|t<=(now*1000.) as u64){let _=self.game.world.expire_at(id,((now+30.)*1000.) as u64);}}let events=self.game.world.tick((now*1000.) as u64,128);let changed=self.game.special.tick(&mut self.game.world,&self.game.catalog,self.game.rate,now,&events);for id in changed{let _=self.box_update(None,id,now);let _=self.recycler_anim(None,id,now);}
  self.vehicle_tick(now);/*DOORAUTO*/{let closed=self.game.buildings.auto_close_doors(now);if !closed.is_empty(){for &id in &closed{eprintln!("DOORAUTO close {}",id);if let Some(e)=self.game.world.get(id){if let Ok(m)=self.wire.door_state(e,false){for q in self.peers.values().filter(|q|q.initialized&&q.replicas.contains(id)){let _=q.out.send(vec![m.clone()],now);}}}}self.capture_extra(now);}} let consume=now>=self.next_upkeep;if consume{self.next_upkeep=now+10.;}if consume||now>=self.next_cup_sync{self.next_cup_sync=now+0.5;self.sync_cupboards(None,now,consume);}if consume{let changed=self.game.buildings.decay(&mut self.game.world,&self.game.special);for q in self.peers.values().filter(|q|q.initialized){let msgs:Vec<_>=changed.iter().filter(|id|q.replicas.contains(**id)).filter_map(|id|self.game.world.get(*id).and_then(|e|self.wire.piece_health(e).ok())).collect();let _=q.out.send(msgs,now);}if now>=self.next_extra_full{self.capture_extra(now);}}
  // Send the prefab death RPC before replica destruction.
  let removed=self.game.world.take_removed_pieces();for e in removed{let packets=self.wire.piece_destroy_packets(&e);for q in self.peers.values_mut().filter(|q|q.initialized&&q.replicas.contains(e.id)){if q.out.send(packets.clone(),now).is_ok(){q.replicas.forget(e.id);}}}
  let collapsed={let g=&mut self.game;let terrain=&g.terrain;let scene=&g.scene;g.buildings.collapse_deployables(&mut g.world,&mut g.special,&g.geometry,now,|p|terrain.height(p[0],p[2]).map(|h|scene.floor_below(p).map_or(h,|s|h.max(s))))};
  if !collapsed.is_empty(){for q in self.peers.values_mut().filter(|q|q.initialized){for e in &collapsed{if q.player.open_box==Some(e.id){q.player.open_box=None;}if q.replicas.contains(e.id){let mut packets=Vec::new();if let Ok(fx)=self.wire.piece_death(e){packets.push(fx);}packets.push(network_wire::remove(e.id,true));if q.out.send(packets,now).is_ok(){q.replicas.forget(e.id);}}}}self.next_cup_sync=0.;self.capture_extra(now);}
  self.backpack_tick(now);
  let list=if now>=self.next_list{self.next_list=now+0.5;let rows:Vec<_>=self.peers.values().filter(|q|q.initialized&&q.kick_at.is_none()).map(|q|{let a=q.identity.id();let n=self.display_name(a,q.identity.name(),q.ac_normal);(a.to_string(),n)}).collect();self.list_component.and_then(|c|self.wire.player_list_component(&rows,c).ok())}else{None};
  self.replica_error_log.retain(|id,_|self.peers.contains_key(id));let replica_budget=if self.peers.len()>40{8}else{16};
  for (&id,p) in &mut self.peers{if !p.initialized{continue;}
   let result=(||->io::Result<()>{
    if let Some(m)=&list{if p.list_sig!=*m{let info=self.wire.rpc(p.player.id,"Oxide.PlayerManager$$TargetUpdateServerInfo",&[wire::Value::String(Some(self.name.clone())),wire::Value::I(self.capacity as i64)])?;p.out.send(vec![m.clone(),info],now)?;p.list_sig=m.clone();}}
    if p.health_refresh.is_some_and(|t|now>=t){p.health_refresh=None;p.out.send(vec![self.wire.health(&p.player)?],now)?;}if now>=p.next_hud{p.next_hud=now+0.5;let hud=self.game.special.cupboard_hud_full(&self.game.world,p.player.position,&p.identity.id().to_ascii_uppercase());if p.cupboard_sig!=Some(hud){p.out.send(vec![self.wire.cupboard_hud_full(p.player.id,hud.0,hud.1,hud.2)?],now)?;p.cupboard_sig=Some(hud);}}
    if p.player.health>0.&&!p.player.queue.jobs().is_empty(){let old=p.player.slots.clone();let old_jobs=p.player.queue.jobs().clone();/*WBENCH*/let r0=self.game.rate;let pp=p.player.position;let near=self.game.world.iter().any(|e|e.kind.as_ref()=="workbench"&&{let d=[e.position[0]-pp[0],e.position[1]-pp[1],e.position[2]-pp[2]];d[0]*d[0]+d[1]*d[1]+d[2]*d[2]<2.25});if near{self.game.rate=r0*2.;}{static L:std::sync::Mutex<f64>=std::sync::Mutex::new(0.);let mut l=L.lock().unwrap();if now-*l>2.{*l=now;let dm=self.game.world.iter().filter(|e|e.kind.as_ref()=="workbench").map(|e|{let d=[e.position[0]-pp[0],e.position[1]-pp[1],e.position[2]-pp[2]];(d[0]*d[0]+d[1]*d[1]+d[2]*d[2]).sqrt()}).fold(f64::MAX,f64::min);eprintln!("WBDBG rate={} near={} dist={:.2}",r0,near,dm);}}/*WBDBG*/let _=self.game.craft_tick(&mut p.player,now);self.game.rate=r0;let mut batch=self.wire.slot_delta(id,&old,&p.player.slots)?;if network_wire::changed_jobs(&old_jobs,p.player.queue.jobs()){batch.extend(network_wire::craft_sync(&p.player)?);}p.out.send(batch,now)?;}
    let restore:Vec<_>=p.lock_reclose.iter().filter(|(_,t)|now>=**t).map(|(&id,_)|id).collect();for id in restore{p.lock_reclose.remove(&id);if p.replicas.contains(id){if let (Some(e),Some((coded,locked)))=(self.game.world.get(id),self.game.buildings.lock_visual(id).or_else(||self.game.special.lock_visual(id))){let mut msgs=self.wire.python_lock_visual(e,coded,locked,false)?;if let Some(open)=self.game.buildings.door(id){msgs.push(self.wire.door_delta(e,open)?);}p.out.send(msgs,now)?;}}}p.lock_refresh.retain(|_,t|now<*t);let excluded=p.lock_refresh.keys().copied().collect();if now<p.next_replica||p.out.pending.load(Ordering::Acquire)>=REPLICA_BACKLOG||p.out.bytes.load(Ordering::Acquire)>OPTIONAL_PENDING_BYTES{return Ok(());}p.next_replica=now+0.2;let stable=p.player.open_box.into_iter().filter(|id|self.game.special.accessible(&self.game.world,*id,p.player.position)).map(revoked_state::special::box_world_id).collect();let plan=p.replicas.plan_excluding(&self.game.world,p.player.position,&stable,replica_budget,&excluded)?;let mut batch=Vec::new();for &change in plan.changes(){match change{Change::Spawn(n)=>{let e=self.game.world.get(n).ok_or_else(||error("missing entity"))?;batch.push(self.wire.entity_with_lock(e,self.game.buildings.lock_visual(n).or_else(||self.game.special.lock_visual(n)),self.game.buildings.door(n))?);if e.kind.as_ref()=="animal"{batch.push(self.wire.animal_anim(e,!e.animal_dead&&self.wildlife_states.get(&n).copied().unwrap_or(false))?);if e.animal_dead{batch.push(self.wire.animal_death(e)?);}else{batch.push(self.wire.animal_health(e)?);}}if self.game.special.parked(n){batch.push(revoked_state::vehicle::parked_packet(e,self.vehicle_rpcs.get(&n).copied(),0.));}if let Some(b)=self.game.special.boxes.get(&n).filter(|b|b.panel=="shop"){batch.push(self.wire.vending_state(e,!b.orders.is_empty())?);}if e.kind.as_ref()=="cupboard"{batch.push(self.wire.cupboard_state(e,self.game.special.cup_states.get(&n).copied().unwrap_or_default())?);}if e.kind.as_ref()=="piece"{batch.push(self.wire.piece_health(e)?);if e.grade>0{batch.extend(self.wire.piece_grade(e,false)?);}}if let Some((coded,locked))=self.game.buildings.lock_visual(n).or_else(||self.game.special.lock_visual(n)){batch.extend(self.wire.python_lock_visual(e,coded,locked,true)?);p.lock_reclose.insert(n,now+0.8);}if let Some(b)=self.game.special.boxes.get(&n).filter(|b|b.running){match b.panel{"recycler"=>batch.push(self.wire.recycler_state(e,true)?),"furnace"=>batch.push(self.wire.furnace_state(e,true)?),"loot" if e.kind.as_ref()=="mining_quarry"=>batch.push(self.wire.quarry_state(e,true)?),_=>{}}}},Change::Hide(n)=>batch.push(network_wire::remove(n,false)),Change::Destroy(n)=>batch.push(network_wire::remove(n,true))}}
    p.out.send(batch,now)?;if !p.replicas.commit(plan){return Err(error("stale replica plan"));}Ok(())
   })();if let Err(e)=result{let last=self.replica_error_log.entry(id).or_insert(-10.);if now-*last>=5.{eprintln!("NET replica tick retry: player={id}; uptime={now:.1}; {e}");*last=now;}}
  }
 }
}
// One thread owns the authoritative world. Socket, database and external API
// workers submit bounded commands rather than taking a shared gameplay mutex.
type WorldJob=Box<dyn FnOnce(&mut Runtime)+Send+'static>;
struct WorldHandle{tx:SyncSender<WorldJob>,stop:Arc<AtomicBool>}
impl WorldHandle{
 fn call<T:Send+'static>(&self,f:impl FnOnce(&mut Runtime)->T+Send+'static)->io::Result<T>{
  let (tx,rx)=mpsc::sync_channel(1);self.tx.send(Box::new(move|r|{let _=tx.send(f(r));})).map_err(|_|error("world stopped"))?;
  rx.recv().map_err(|_|error("world stopped"))
 }
 fn status<T:Send+'static>(&self,f:impl FnOnce(&mut Runtime)->T+Send+'static)->io::Result<T>{
  let (tx,rx)=mpsc::sync_channel(1);self.tx.try_send(Box::new(move|r|{let _=tx.send(f(r));})).map_err(|_|error("world busy"))?;
  rx.recv_timeout(Duration::from_millis(250)).map_err(|_|error("world busy"))
 }
}
struct Context{runtime:WorldHandle,pf:PlayFab,settings_path:PathBuf,db:PathBuf,allow:BTreeSet<String>,allowlist_only:bool,capacity:AtomicUsize,started:Instant}
struct Permit(Arc<AtomicUsize>);impl Drop for Permit{fn drop(&mut self){self.0.fetch_sub(1,Ordering::AcqRel);}}
// Independent heartbeat reader; bounded FIFO for gameplay commands.
fn transient(e:&io::Error)->bool{matches!(e.kind(),io::ErrorKind::WouldBlock|io::ErrorKind::TimedOut|io::ErrorKind::Interrupted)}
struct TimedFrame<'a>{stream:&'a mut TcpStream,deadline:Instant}
impl Read for TimedFrame<'_>{fn read(&mut self,b:&mut [u8])->io::Result<usize>{loop{let left=self.deadline.saturating_duration_since(Instant::now());if left.is_zero(){return Err(io::Error::new(io::ErrorKind::TimedOut,"inbound frame deadline"));}self.stream.set_read_timeout(Some(left.min(Duration::from_secs(2))))?;match self.stream.read(b){Err(e) if transient(&e)=>continue,v=>return v}}}}
fn write_frame(w:&mut TcpStream,frame:&[u8])->io::Result<()>{let deadline=Instant::now()+Duration::from_secs(15);let mut off=0;while off<frame.len(){if Instant::now()>=deadline{return Err(io::Error::new(io::ErrorKind::TimedOut,"outbound frame deadline"));}match w.write(&frame[off..]){Ok(0)=>return Err(io::Error::new(io::ErrorKind::WriteZero,"socket write zero")),Ok(n)=>off+=n,Err(e) if transient(&e)=>continue,Err(e)=>return Err(e)}}Ok(())}
struct InBatch{arrival:f64,messages:Vec<Vec<u8>>}
type WireTrace=(usize,u16,Option<u32>,Option<u8>,Option<u16>,usize);
#[derive(Default)]struct LinkStats{pings:AtomicUsize,pongs:AtomicUsize,last_rx:AtomicUsize,last_ping:AtomicUsize,last_pong:AtomicUsize,last_tx_id:AtomicUsize,stale_objects:AtomicUsize,recent:std::sync::Mutex<std::collections::VecDeque<WireTrace>>}
// Per-TCP-connection, FIFO writer-owned object registry. Never share it with other clients.
#[derive(Default)]struct WireLife{known:BTreeSet<u32>}
fn wire_object(raw:&[u8])->Option<(u16,u32,Option<u8>,Option<u16>)>{
 let mut r=wire::Reader::new(raw);let mid=u16::from_le_bytes(r.array::<2>().ok()?);
 if ![wire::message_id("Mirror.SpawnMessage"),wire::message_id("Mirror.ObjectDestroyMessage"),wire::message_id("Mirror.ObjectHideMessage"),wire::message_id("Mirror.RpcMessage"),wire::message_id("Mirror.EntityStateMessage")].contains(&mid){return None;}
 let id=u32::try_from(r.uint().ok()?).ok()?;let (comp,hash)=if mid==wire::message_id("Mirror.RpcMessage"){(Some(r.array::<1>().ok()?[0]),Some(u16::from_le_bytes(r.array::<2>().ok()?)))}else{(None,None)};Some((mid,id,comp,hash))
}
impl WireLife{
 fn allow(&mut self,raw:&[u8])->bool{let Some((mid,id,_,_))=wire_object(raw)else{return true;};
  if mid==wire::message_id("Mirror.SpawnMessage"){let fresh=self.known.insert(id);return fresh||id>=10000;}
  if mid==wire::message_id("Mirror.ObjectDestroyMessage")||mid==wire::message_id("Mirror.ObjectHideMessage"){return self.known.remove(&id);}
  // Player IDs are allocated below 10000. Do not send stale player RPC/SyncVar after retire or before spawn.
  // Preserve scene/world and special proxy traffic; their namespaces may differ by client build.
  !(id>0&&id<10000)||self.known.contains(&id)
 }
}
static NEXT_LINK:AtomicUsize=AtomicUsize::new(1);
fn write_tracked(w:&mut TcpStream,mut frame:Vec<u8>,started:Instant,stats:&LinkStats,pong:bool,life:&mut WireLife,link:usize)->io::Result<()>{
 let stamp=started.elapsed().as_secs_f64();if frame.len()>=12{frame[4..12].copy_from_slice(&stamp.to_le_bytes());}
 let mut traces=Vec::new();let mut chat_written=Vec::new();
 if !pong{
  let (_,messages)=wire::unbatch(&frame[4..]).map_err(werr)?;let count=messages.len();let mut kept=Vec::with_capacity(count);
  for raw in messages{let is_chat=wire_object(raw).is_some_and(|(_,_,_,h)|h==Some(8412));if life.allow(raw){if is_chat{chat_written.push((wire_object(raw).unwrap().1,chat_fingerprint(raw)));}let mid=u16::from_le_bytes([raw[0],raw[1]]);let (id,comp,hash)=wire_object(raw).map(|(_,id,c,h)|(Some(id),c,h)).unwrap_or((None,None,None));traces.push((0,mid,id,comp,hash,raw.len()));kept.push(raw);}else{if is_chat{eprintln!("CHAT_DROP link={link} packet={:016x} reason=unknown_object target={:?}",chat_fingerprint(raw),wire_object(raw));}let n=stats.stale_objects.fetch_add(1,Ordering::Relaxed);if n<4{eprintln!("NET stale object skipped: link={link}; object={:?}",wire_object(raw));}}}
  if kept.is_empty(){return Ok(());}if kept.len()!=count{frame=wire::frame(&wire::batch(&kept,stamp).map_err(werr)?).map_err(werr)?;}
 }
 if let Err(e)=write_frame(w,&frame){for (id,fp) in &chat_written{eprintln!("CHAT_WRITE_ERROR link={link} recipient={id} packet={fp:016x} reason={e}");}return Err(e);}for (id,fp) in chat_written{eprintln!("CHAT_WRITTEN link={link} recipient={id} packet={fp:016x} uptime={:.3}",started.elapsed().as_secs_f64());}let ms=started.elapsed().as_millis() as usize;
 if pong{stats.pongs.fetch_add(1,Ordering::Relaxed);stats.last_pong.store(ms,Ordering::Relaxed);}else if let Ok(mut recent)=stats.recent.lock(){for mut t in traces{t.0=ms;stats.last_tx_id.store(t.1 as usize,Ordering::Relaxed);if recent.len()>=32{recent.pop_front();}recent.push_back(t);}}Ok(())
}
fn local_spawn_id(frame:&[u8])->Option<u32>{let (_,msgs)=wire::unbatch(frame.get(4..)?).ok()?;msgs.into_iter().find_map(|raw|{let mut r=wire::Reader::new(raw);if u16::from_le_bytes(r.array::<2>().ok()?)!=wire::message_id("Mirror.SpawnMessage"){return None;}let id=u32::try_from(r.uint().ok()?).ok()?;(r.array::<1>().ok()?[0]==1).then_some(id)})}
fn drain_chat(writer:&mut TcpStream,rx:&mpsc::Receiver<Vec<u8>>,bytes:&AtomicUsize,started:Instant,stats:&LinkStats,life:&mut WireLife,link:usize)->io::Result<()>{for _ in 0..16{let Ok(f)=rx.try_recv()else{break;};let n=f.len();let result=write_tracked(writer,f,started,stats,false,life,link);bytes.fetch_sub(n,Ordering::AcqRel);result?;}Ok(())}
fn session_thread(mut stream:TcpStream,ctx:Arc<Context>)->io::Result<()>{
 stream.set_nonblocking(false)?;stream.set_nodelay(true)?;stream.set_write_timeout(Some(Duration::from_secs(1)))?;
 let link=NEXT_LINK.fetch_add(1,Ordering::Relaxed);let connected=Instant::now();let stats=Arc::new(LinkStats::default());let socket=Arc::new(stream.try_clone()?);let mut writer=stream.try_clone()?;let ws=socket.clone();let (tx,rx)=mpsc::sync_channel::<OutBatch>(OUT_QUEUE);let (ptx,prx)=mpsc::sync_channel::<Vec<u8>>(128);let pending=Arc::new(AtomicUsize::new(0));let writer_pending=pending.clone();let bytes=Arc::new(AtomicUsize::new(0));let writer_bytes=bytes.clone();let (chat_tx,chat_rx)=mpsc::channel::<Vec<u8>>();let chat_bytes=Arc::new(AtomicUsize::new(0));let writer_chat_bytes=chat_bytes.clone();let chat_owner=Arc::new(AtomicUsize::new(0));let writer_owner=chat_owner.clone();let out=Out{tx,priority:Some(ptx),chat_tx:Some(chat_tx),chat_bytes,chat_owner,socket,pending,bytes,skipped:Arc::new(AtomicUsize::new(0))};
 let started=ctx.started;let wstats=stats.clone();let writer_thread=thread::Builder::new().name("test-writer".into()).spawn(move||{let mut life=WireLife::default();let result=(||->io::Result<()>{loop{while let Ok(f)=prx.try_recv(){write_tracked(&mut writer,f,started,&wstats,true,&mut life,link)?;}drain_chat(&mut writer,&chat_rx,&writer_chat_bytes,started,&wstats,&mut life,link)?;match rx.recv_timeout(Duration::from_millis(5)){Ok(batch)=>{let mut own_after=None;for f in batch.frames{while let Ok(p)=prx.try_recv(){write_tracked(&mut writer,p,started,&wstats,true,&mut life,link)?;}if own_after.is_none(){drain_chat(&mut writer,&chat_rx,&writer_chat_bytes,started,&wstats,&mut life,link)?;}let own=local_spawn_id(&f);write_tracked(&mut writer,f,started,&wstats,false,&mut life,link)?;if own.is_some(){own_after=own;}}if let Some(id)=own_after{writer_owner.store(id as usize,Ordering::Release);}writer_bytes.fetch_sub(batch.bytes,Ordering::AcqRel);writer_pending.fetch_sub(1,Ordering::AcqRel);},Err(mpsc::RecvTimeoutError::Timeout)=>{if stopping(){return Ok(());}},Err(mpsc::RecvTimeoutError::Disconnected)=>return Ok(())}}})();if let Err(e)=result{eprintln!("NET writer ended: link={link}; reason={:?}: {e}; pending={}",e.kind(),writer_pending.load(Ordering::Relaxed));}let _=ws.shutdown(Shutdown::Both);})?;
 let (in_tx,in_rx)=mpsc::sync_channel::<InBatch>(128);let (end_tx,end_rx)=mpsc::sync_channel::<io::Result<()>>(1);let rout=out.clone();let rstats=stats.clone();let active=Arc::new(AtomicBool::new(false));let reader_active=active.clone();
 let reader_thread=thread::Builder::new().name("net-heartbeat-reader".into()).spawn(move||{let result=(||->io::Result<()>{loop{if stopping(){return Ok(());}let deadline=Instant::now()+Duration::from_secs(if reader_active.load(Ordering::Acquire){120}else{60});let Some(data)=transport::read_frame(&mut TimedFrame{stream:&mut stream,deadline})? else{return Ok(());};let arrival=started.elapsed().as_secs_f64();rstats.last_rx.store(started.elapsed().as_millis() as usize,Ordering::Relaxed);let (_,raws)=wire::unbatch(&data).map_err(werr)?;let mut messages=Vec::new();for raw in raws{if let Some((owner,hash))=chat_command_meta(raw){eprintln!("CHAT_RX link={link} owner={owner} hash={hash} bytes={} packet={:016x} uptime={arrival:.3}",raw.len(),chat_fingerprint(raw));}match transport::control(raw,arrival){Ok(transport::Control::Pong(p))=>{rstats.pings.fetch_add(1,Ordering::Relaxed);rstats.last_ping.store(started.elapsed().as_millis() as usize,Ordering::Relaxed);rout.pong(p,started.elapsed().as_secs_f64())?;},Ok(transport::Control::Snapshot)=>{},Ok(transport::Control::Other)=>messages.push(raw.to_vec()),Err(_) if reader_active.load(Ordering::Acquire)=>{},Err(e)=>return Err(werr(e))}}if !messages.is_empty(){in_tx.try_send(InBatch{arrival,messages}).map_err(|_|error("inbound command queue unavailable"))?;}}})();let _=end_tx.send(result);drop(in_tx);})?;
 let mut last_lock_log=0.;let mut verified=None;let mut player=None;let mut retired=BTreeSet::new();let mut gate:Option<String>=None;let login_deadline=Instant::now()+Duration::from_secs(60);
 let result=(||->io::Result<()>{loop{let batch=if player.is_none(){match in_rx.recv_timeout(login_deadline.saturating_duration_since(Instant::now())){Ok(b)=>b,Err(mpsc::RecvTimeoutError::Timeout)=>return Err(error("login deadline")),Err(mpsc::RecvTimeoutError::Disconnected)=>return end_rx.recv().unwrap_or_else(|_|Err(error("reader stopped")))}}else{match in_rx.recv(){Ok(b)=>b,Err(_)=>return end_rx.recv().unwrap_or_else(|_|Err(error("reader stopped")))}};
  let arrival=batch.arrival;let mut messages:Vec<&[u8]>=batch.messages.iter().map(Vec::as_slice).collect();if let Some(id)=player{session::prioritize_frame(&mut messages,id);}
  for raw in messages{if stopping(){return Ok(());}let now=ctx.started.elapsed().as_secs_f64();
   if verified.is_none(){let request=session::login(raw)?;let settings=Settings::open(&ctx.settings_path)?;let account=session::verified_login(&request,&ctx.pf)?;if ctx.allowlist_only&&!ctx.allow.contains(&account.id().to_ascii_uppercase()){return Err(error("account not allowed for isolated test"));}
    if let Some(reason)=session::version_gate(request.version){gate=Some(reason.to_string());eprintln!("NET VERSION REJECT link={link} received={} required={}",request.version,session::VERSION);}
    else if !settings.public(){let stamp=unix()?;let mut db=revoked_access::open(&ctx.db).map_err(|_|error("pass database unavailable"))?;
     gate=match revoked_access::status(&mut db,account.id(),stamp).map_err(|_|error("pass database check failed"))?{
      revoked_access::State::Active(_)=>None,
      revoked_access::State::Unlinked=>Some(match revoked_access::issue_link_code(&ctx.db,account.id(),stamp).map_err(|_|error("link code unavailable"))?{Some(code)=>format!("Telegram: /link {code} (5 минут)"),None=>"Проверь проходку в боте и перезайди".into()}),
      revoked_access::State::Pending=>Some("Проходка не начислена".into()),revoked_access::State::Expired(_)=>Some("Проходка истекла".into()),};}
    let acc=account.id().to_string();let stamp=unix()?;let (ban,scene)=ctx.runtime.call(move|r|->io::Result<_>{let ban=r.moderation.ban(&acc,stamp).map(|b|format!("Бан {}. Причина: {}",b.span(stamp),b.reason));Ok((ban,session::scene_messages(r.wire.scene())?))})??;if gate.is_none() && ban.is_some(){gate=ban;}out.send(scene.into_iter().collect(),now)?;verified=Some(account);continue;
   }
   if let Some(reason)=gate.as_ref(){
    if session::is_ready(raw){
     // Quarantined self-only object. Never enters the peer registry or receives world data.
     let a=verified.as_ref().unwrap().clone();let reason=reason.clone();let (spawn,msgs)=ctx.runtime.call(move|r|->io::Result<_>{let p=r.game.spawn_local(1,0,now)?;let spawn=spawn_wire::spawn_message(&p,a.id(),a.name(),true,&r.visuals).map_err(werr)?;
      let say=r.wire.server_chat(1,&reason)?;
      let kick=r.wire.rpc(1,"Oxide.PlayerManager$$TargetKick",&[wire::Value::String(Some(network_wire::server_notice(&reason)))])?;Ok((spawn,vec![say,kick]))})??;
     out.send(vec![wire::message("Mirror.ObjectSpawnStartedMessage",&[]),spawn,wire::message("Mirror.ObjectSpawnFinishedMessage",&[])],now)?;
     thread::sleep(Duration::from_secs(1));out.send(msgs,ctx.started.elapsed().as_secs_f64())?;thread::sleep(Duration::from_secs(2));return Ok(());
    }continue;
   }
   if session::is_ready(raw){if player.is_none(){let account=verified.as_ref().unwrap().clone();let output=out.clone();player=Some(ctx.runtime.call(move|r|r.admit(account,output,now))??);active.store(true,Ordering::Release);eprintln!("NET admitted: link={link}; player={}",player.unwrap());}continue;}
   let Some(id)=player else{if chat_command_meta(raw).is_some(){eprintln!("CHAT_REJECT link={link} reason=no_player");}continue;};
   if session::command_owner(raw).is_some_and(|owner|retired.contains(&owner)){if chat_command_meta(raw).is_some(){eprintln!("CHAT_REJECT link={link} player={id} reason=retired_owner");}continue;}
   if let Some(m)=revoked_state::vehicle::decode(raw){ctx.runtime.call(move|r|r.vehicle_motion(id,m,now))??;continue;}
   if session::command_owner(raw).is_some_and(|owner|owner!=id){if chat_command_meta(raw).is_some(){eprintln!("CHAT_REJECT link={link} player={id} reason=wrong_owner");}continue;}
   let cmd=match session::command(raw,id){Ok(c)=>c,Err(e) if matches!(e.kind(),io::ErrorKind::Unsupported|io::ErrorKind::InvalidData)=>{if chat_command_meta(raw).is_some(){eprintln!("CHAT_REJECT link={link} player={id} reason=decode_error error={e}");}continue;},Err(e)=>return Err(e)};
   if matches!(&cmd.action,Action::Chat(t)|Action::Console(t) if matches!(t.trim(),"/link"|"/tgcode")){eprintln!("CHAT_COMMAND link={link} player={id} kind=link");
    let account=verified.as_ref().unwrap();
    if !ctx.runtime.call(move|r|r.peers.get(&id).is_some_and(|p|p.initialized))?{continue;}
    let text=match revoked_access::issue_link_code(&ctx.db,account.id(),unix()?){Ok(Some(code))=>format!("В личке бота: /link {code} (5 минут)"),Ok(None)=>"Telegram уже привязан".into(),Err(_)=>"Привязка временно недоступна".into()};
    if let Some(msg)=ctx.runtime.call(move|r|->io::Result<_>{if r.peers.contains_key(&id){Ok(Some(r.wire.server_chat(id,&text)?))}else{Ok(None)}})??{out.send(vec![msg],now)?;}continue;
   }
   let is_chat=matches!(&cmd.action,Action::Chat(_)|Action::Console(_));if is_chat{eprintln!("CHAT_DISPATCH link={link} player={id} packet={:016x} receive_wait_ms={:.1}",chat_fingerprint(raw),(now-arrival).max(0.)*1000.);}let wait=Instant::now();let started=ctx.started;let (new,waited,elapsed)=ctx.runtime.call(move|r|->io::Result<_>{let waited=wait.elapsed();let work=Instant::now();let new=r.dispatch_received(id,cmd,started.elapsed().as_secs_f64(),arrival)?;Ok((new,waited,work.elapsed()))})??;if (waited.as_millis()>100||elapsed.as_millis()>100)&&now>=last_lock_log{eprintln!("NET slow command: player={id}; wait_ms={}; work_ms={}; uptime={now:.1}",waited.as_millis(),elapsed.as_millis());last_lock_log=now+5.;}if new!=id{retired.insert(id);player=Some(new);}
  }
 }})();
 let ms=ctx.started.elapsed().as_millis() as usize;let age=|v:&AtomicUsize|{let t=v.load(Ordering::Relaxed);if t==0{None}else{Some(ms.saturating_sub(t))}};
 eprintln!("NET session ended: link={link}; player={player:?}; uptime={:.1}; connected_s={:.1}; reason={}; pings={}; pongs={}; rx_age_ms={:?}; ping_age_ms={:?}; pong_age_ms={:?}; last_game_msg_id={}; queue={}",ctx.started.elapsed().as_secs_f64(),connected.elapsed().as_secs_f64(),match &result{Ok(())=>"peer EOF or orderly shutdown".to_string(),Err(e)=>format!("{:?}: {e}",e.kind())},stats.pings.load(Ordering::Relaxed),stats.pongs.load(Ordering::Relaxed),age(&stats.last_rx),age(&stats.last_ping),age(&stats.last_pong),stats.last_tx_id.load(Ordering::Relaxed),out.pending.load(Ordering::Relaxed));
 eprintln!("NET stale object total: link={link}; count={}",stats.stale_objects.load(Ordering::Relaxed));
 if let Ok(recent)=stats.recent.lock(){eprintln!("NET last outbound: link={link}; player={player:?}; (uptime_ms,msg_id,net_id,component,rpc_hash,bytes)={recent:?}");}
 out.close();drop(in_rx);let _=reader_thread.join();if let Some(id)=player{let now=ctx.started.elapsed().as_secs_f64();let _=ctx.runtime.call(move|r|r.disconnect(id,now));}drop(out);let _=writer_thread.join();result
}
fn main()->Result<(),Box<dyn std::error::Error>>{
 let root=PathBuf::from(std::env::args_os().nth(1).unwrap_or_else(||".".into()));let dir=root.join("01_SURVIVAL_1X_7778");
 let title=std::env::var("PLAYFAB_TITLE_ID")?;let secret=std::env::var("PLAYFAB_SECRET_KEY")?;let pf=PlayFab::new(&title,&secret).map_err(|_|error("PlayFab configuration"))?;
 let fresh=std::env::var("REVOKED_FRESH_INSTANCE").as_deref()==Ok("1");
 let allow:BTreeSet<_>=std::env::var("REVOKED_TEST_ACCOUNTS").unwrap_or_default().split(',').map(|v|v.trim().to_ascii_uppercase()).filter(|s|!s.is_empty()).collect();if (!fresh&&allow.is_empty())||allow.len()>80||allow.iter().any(|s|s.len()>64||!s.bytes().all(|b|b.is_ascii_hexdigit())){return Err(error("invalid test account allowlist").into());}
 let db=PathBuf::from(std::env::var_os("REVOKED_TEST_PASS_DB").ok_or_else(||error("set path to isolated copy of pass database"))?);
 // Public mode still requires PlayFab and the explicit test allowlist.
 let settings_path=root.join("solo_settings.json");let _=Settings::open(&settings_path)?;let _=revoked_access::open(&db).map_err(|_|error("cannot read test pass database"))?;
 let mut game=Game::open(&root)?;let wire=NetworkWire::open(&dir)?;let visuals=Visuals::open(&dir.join("world_manifest.json"))?;
 for e in game.world.iter(){wire.entity(e)?;} // reject missing/malformed prefab before listening
 let save_path=root.join("rust_test_players_v1.json");
 // External testing requires explicit opt-in. Keep the control socket private.
 let port=match std::env::var("REVOKED_TEST_PORT") {
  Ok(value)=>value.parse::<u16>().map_err(|_|error("invalid isolated test port"))?,
  Err(std::env::VarError::NotPresent)=>7798,
  Err(_)=>return Err(error("invalid isolated test port").into()),
 };
 let bind=std::env::var("REVOKED_TEST_BIND").unwrap_or_else(|_|"127.0.0.1".into());
 if !matches!(bind.as_str(),"127.0.0.1"|"0.0.0.0"){return Err(error("test bind must be 127.0.0.1 or 0.0.0.0").into());}
 if bind=="0.0.0.0"&&std::env::var("REVOKED_TEST_EXTERNAL").as_deref()!=Ok("1"){return Err(error("external test requires REVOKED_TEST_EXTERNAL=1").into());}
 let listener=TcpListener::bind((bind.as_str(),port))?;
 let local_addr=listener.local_addr()?;
 let saves=TestSaves::open(&save_path)?;let kits=match saves.extra().and_then(|v|v.get("kits")){Some(v)=>serde_json::from_value(v.clone())?,None=>revoked_state::kits::Kits::default()};let mut teams=revoked_state::teams::Teams::default();let mut moderation=Moderation::default();let mut hidden=BTreeSet::<String>::new();let mut nicknames=BTreeMap::<String,String>::new();let mut roles=Roles::default();let mut skin_denied=BTreeSet::new();let mut build_map=revoked_state::building::BuildMap::default();let mut crate_edits=revoked_state::special::CrateEdits::default();if let Some(extra)=saves.extra(){if let Some(v)=extra.get("build_map"){build_map=revoked_state::building::BuildMap::restore(v)?;}if let Some(v)=extra.get("crate_edits"){crate_edits=revoked_state::special::CrateEdits::restore(v,&mut game.special,&mut game.world,&game.catalog,game.rate)?;}if let Some(boxes)=extra.get("containers"){game.special.restore(&mut game.world,&game.catalog,boxes)?;}if let Some(b)=extra.get("buildings"){game.buildings.restore(&mut game.world,b)?;}if let Some(t)=extra.get("teams"){teams=revoked_state::teams::Teams::restore(t)?;}if let Some(m)=extra.get("moderation"){moderation=Moderation::restore(m)?;}if let Some(h)=extra.get("hidden_dev"){hidden=serde_json::from_value(h.clone())?;}if let Some(n)=extra.get("nicknames"){nicknames=serde_json::from_value(n.clone())?;}if let Some(r)=extra.get("roles"){roles=Roles::restore(r)?;}if let Some(v)=extra.get("skin_denied"){skin_denied=serde_json::from_value(v.clone())?;}}let live_mode=std::env::var("AVIS_LIVE_CONFIG").as_deref()==Ok("1");let config_account=allow.iter().next().cloned().unwrap_or_default();if live_mode&&config_account.is_empty(){return Err(error("Live CloudScript needs a configuration account; fresh local metadata does not").into());}let config_cache=root.join("playfab_live_config.json");let initial_config=if live_mode{match pf.live_config(&config_account,port){Ok(v)=>{if let Err(e)=revoked_state::playfab::save_live_cache(&config_cache,&title,port,&v){eprintln!("PlayFab config cache write failed: {:?}",e.kind());}Some(v)},Err(e)=>{eprintln!("PlayFab startup config unavailable: {:?}; trying last valid cache",e);match revoked_state::playfab::load_live_cache(&config_cache,&title,port){Ok(v)=>{eprintln!("Using cached PlayFab revision {}",v.revision);Some(v)},Err(_)=>{eprintln!("No valid PlayFab config; service stays running, admissions paused until LIVE revision is available");None}}}}}else{None};let name=initial_config.as_ref().map(|v|v.name.clone()).unwrap_or_else(||if live_mode{"Waiting for PlayFab LIVE configuration".into()}else{std::env::var("AVIS_SERVER_NAME").unwrap_or_else(|_|"[GLOBAL] Avis Survival 1X".into())});let capacity=initial_config.as_ref().map_or(if live_mode{0}else{MAX_CLIENTS},|v|v.capacity);let revision=initial_config.as_ref().map_or(0,|v|v.revision);
 if name.trim().is_empty()||name.len()>128||name.chars().any(|c|c.is_control()){return Err(error("invalid server name").into());}
 let publish=std::env::var("AVIS_REPORT").as_deref()==Ok("1");
 if publish&&(port!=7798||bind!="0.0.0.0"){return Err(error("test heartbeat requires external port 7798").into());}
 let owners:BTreeSet<_>=std::env::var("AVIS_DEV_ACCOUNTS").unwrap_or_default().split(',').map(|s|s.trim().to_ascii_uppercase()).filter(|s|allow.contains(s)).collect();
 let mut dev=dev_roles::DevGrants::open(owners,root.join("dev_grants.json"))?;if fresh{dev.set_external(dev_roles::read_external(&root.join("telegram_dev_grants.json")));}
 let social=live_mode||std::env::var("AVIS_SOCIAL").as_deref()==Ok("1");if social&&(!fresh&&port!=7796||bind!="0.0.0.0"){return Err(error("recovery social requires external port 7796").into());}
 // RECYC: переработчики монументов (координаты из сцены клиента)
 {const R:[(&str,[f64;3],f64);7]=[
  ("Завод (город)",[-275.86,12.67,-26.06],354.0),
  ("АЭС",[997.44,23.99,377.24],241.6),
  ("Заправка 1",[-650.62,4.40,444.47],0.7),
  ("Заправка 2",[78.07,15.50,-756.22],42.9),
  ("Заправка 3",[488.46,39.50,578.00],140.1),
  ("Шахтёр (примерно)",[262.40,7.50,336.60],0.0),
  ("Лесник (примерно)",[-959.10,34.00,290.30],0.0)];
  /*PREC2*/ if !std::path::Path::new("recyc_cabins_v2.flag").exists(){for cp in [[262.40f64,7.50f64,336.60f64],[-959.10f64,34.00f64,290.30f64]]{let old:Vec<u32>=game.special.boxes.iter().filter(|(_,b)|b.panel=="recycler").map(|(id,_)|*id).filter(|id|game.world.get(*id).map(|e|(e.position[0]-cp[0]).powi(2)+(e.position[2]-cp[2]).powi(2)<36.).unwrap_or(false)).collect();for id in old{game.special.boxes.remove(&id);game.world.remove(id);eprintln!("RECYCLER old removed id={id}");}}let _=std::fs::write("recyc_cabins_v2.flag","1");} /*PREC3*/ if !std::path::Path::new("recyc_cabins_del.flag").exists(){for cp in [[262.40f64,7.50f64,336.60f64],[-959.10f64,34.00f64,290.30f64]]{let old:Vec<u32>=game.special.boxes.iter().filter(|(_,b)|b.panel=="recycler").map(|(id,_)|*id).filter(|id|game.world.get(*id).map(|e|(e.position[0]-cp[0]).powi(2)+(e.position[2]-cp[2]).powi(2)<36.).unwrap_or(false)).collect();for id in old{game.special.boxes.remove(&id);game.world.remove(id);eprintln!("RECYCLER cabin removed id={id}");}}let _=std::fs::write("recyc_cabins_del.flag","1");} for (name,pos,yaw) in R{if name.contains("примерно"){continue;}match game.special.spawn_recycler(&mut game.world,pos,yaw){Ok(id)=>eprintln!("RECYCLER seeded {name} id={id}"),Err(e)=>eprintln!("RECYCLER skip {name}: {e}")}}}
 let mut runtime=Runtime{next_bag_sync:0.,structure_hit_at:BTreeMap::new(),extra_dirty:false,next_extra_full:0.,next_list:0.,wildlife_motion:std::env::var("REVOKED_WILDLIFE_SMOOTH").as_deref()!=Ok("0"),wildlife_states:BTreeMap::new(),wildlife_anim_refresh:0.,wildlife_next_send:0.,replica_error_log:BTreeMap::new(),world_rockets:Vec::new(),world_charges:Vec::new(),kits,game,wire,visuals,peers:BTreeMap::new(),next:1,saves,name:name.clone(),capacity,revision,dev,teams,moderation,clock:GameClock::default(),next_clock:0.,hidden,nicknames,night_poll:revoked_state::game_clock::NightPoll::default(),roles,bots:BTreeMap::new(),history:Default::default(),social,zones:revoked_state::pvp::Zones::open_with_manual(&dir.join("zones_override.json"),&root.join("manual_safe_zones.json"))?,vehicle_rpcs:BTreeMap::new(),vehicle_falls:BTreeMap::new(),next_upkeep:10.,next_cup_sync:0.,list_component:Some(2),team_sync:true,skin_denied,build_map,crate_edits};let started=Instant::now();let (world_tx,world_rx)=mpsc::sync_channel::<WorldJob>(256);let world_stop=Arc::new(AtomicBool::new(false));let world_flag=world_stop.clone();let ctx=Arc::new(Context{runtime:WorldHandle{tx:world_tx,stop:world_stop},pf,settings_path,db,allow,allowlist_only:(!fresh&&!live_mode)||std::env::var("REVOKED_TEST_ALLOWLIST_ONLY").as_deref()==Ok("1"),capacity:AtomicUsize::new(capacity),started});
 unsafe {libc::signal(libc::SIGTERM,stop_signal as *const () as libc::sighandler_t);libc::signal(libc::SIGINT,stop_signal as *const () as libc::sighandler_t);}
 let tick_handle=thread::Builder::new().name("game-world-owner".into()).spawn(move||{
  // A missed tick never creates an unbounded catch-up storm. Commands run in
  // FIFO order between tick deadlines; all game state mutations are serialized.
  struct WorldExit;impl Drop for WorldExit{fn drop(&mut self){STOP.store(true,Ordering::Relaxed);}}
  let _exit=WorldExit;let r=&mut runtime;let mut next_world=0.;let mut next_health=15.;let mut next_tick=Instant::now();let mut max_tick_ms=0;let mut max_job_ms=0;let mut jobs=0u64;
  while !world_flag.load(Ordering::Acquire){
   let current=Instant::now();if current>=next_tick{let now=started.elapsed().as_secs_f64();r.relay_moves(now);r.wildlife_tick(now);if now>=next_world{r.tick(now);next_world=now+0.1;}max_tick_ms=max_tick_ms.max(current.elapsed().as_millis());next_tick=current+Duration::from_millis(50);if Instant::now()>=next_tick{next_tick=Instant::now()+Duration::from_millis(1);}
    if now>=next_health{let max_queue=r.peers.values().map(|p|p.out.pending.load(Ordering::Relaxed)).max().unwrap_or(0);let max_bytes=r.peers.values().map(|p|p.out.bytes.load(Ordering::Relaxed)).max().unwrap_or(0);let skipped:u64=r.peers.values().map(|p|p.out.skipped.swap(0,Ordering::Relaxed) as u64).sum();eprintln!("NET health: uptime={now:.1}; peers={}; max_tick_ms={max_tick_ms}; max_world_job_ms={max_job_ms}; jobs={jobs}; queue_max={max_queue}; queue_bytes_max={max_bytes}; optional_skipped={skipped}",r.peers.len());next_health=now+15.;max_tick_ms=0;max_job_ms=0;jobs=0;}
   }
   match world_rx.recv_timeout(next_tick.saturating_duration_since(Instant::now())){Ok(job)=>{let t=Instant::now();job(r);max_job_ms=max_job_ms.max(t.elapsed().as_millis());jobs+=1;},Err(mpsc::RecvTimeoutError::Timeout)=>{},Err(mpsc::RecvTimeoutError::Disconnected)=>break}
  }
 })?;
 let saver=ctx.clone();let periodic_save_path=save_path.clone();let save_handle=thread::Builder::new().name("test-save".into()).spawn(move||{
  let mut next_capture=Instant::now();
  loop{
   thread::sleep(Duration::from_secs(1));if stopping(){break;}
   let capture_due=Instant::now()>=next_capture;if capture_due{next_capture=Instant::now()+Duration::from_secs(5);}let started=saver.started;
   let pending=match saver.runtime.call(move|r|{if capture_due{let capture=Instant::now();r.capture_active(started.elapsed().as_secs_f64());if capture.elapsed().as_millis()>100{eprintln!("NET slow snapshot: {} ms",capture.elapsed().as_millis());}}r.saves.pending_shared()}){Ok(p)=>p,Err(_)=>break};
   if let Some((revision,data))=pending{
    // No gameplay mutex held during JSON serialization, fsync or rename.
    match store::atomic_write_serializable(&periodic_save_path,&data){Ok(())=>{if saver.runtime.call(move|r|r.saves.acknowledge(revision)).is_err(){break;}},Err(e)=>eprintln!("isolated save failed: {:?}",e.kind())}
   }
  }
 })?;
 let control_ctx=ctx.clone();
 let apk_ctx=ctx.clone();
 let control=revoked_state::control::start_with(&root.join("control.sock"),move||{
  let access=Settings::open(&control_ctx.settings_path)?.public();
  let started=control_ctx.started;
  control_ctx.runtime.status(move|r|serde_json::json!({"ok":true,"mode":if fresh{"live-17735e"}else{"isolated-test"},"online":r.peers.values().filter(|p|p.initialized).count(),"capacity":r.capacity,"name":r.name,"playfab_revision":r.revision,"playfab_config_ready":!live_mode||r.capacity>0,"resources":r.game.world.len(),"animals":r.game.world.iter().filter(|e|e.kind.as_ref()=="animal"&&!e.animal_dead).count(),"animal_motion":r.wildlife_motion,"backpacks":r.game.special.boxes.values().filter(|b|b.panel=="playerloot").count(),"rate":r.game.rate,"uptime_seconds":started.elapsed().as_secs(),"access":if access{"public"}else{"passes"}}))
 },move|v|{let now=apk_ctx.started.elapsed().as_secs_f64();apk_ctx.runtime.call(move|r|r.apk_admin(v,now))?})?;
 let rates=ctx.clone();let rate_path=dir.join("server_rates.json");let ext_dev_path=root.join("telegram_dev_grants.json");let rate_handle=thread::spawn(move||while !stopping(){thread::sleep(Duration::from_secs(1));if let Ok(v)=revoked_state::settings::load_rate(&rate_path){let _=rates.runtime.call(move|r|r.game.rate=v);}if fresh{let ext=dev_roles::read_external(&ext_dev_path);let now=rates.started.elapsed().as_secs_f64();let _=rates.runtime.call(move|r|{let changed=r.dev.external_changed(&ext);let former: BTreeSet<_>=if changed{r.peers.values().filter(|p|r.is_dev(p.identity.id())).map(|p|p.player.id).collect()}else{Default::default()};r.dev.set_external(ext);if changed{let ids:Vec<_>=r.peers.keys().copied().collect();for id in ids{if let Some(mut p)=r.peers.remove(&id){if former.contains(&id)&&!r.is_dev(p.identity.id()){p.motion=Default::default();p.god=false;p.plan_piece=None;p.apk_proof=None;if p.invisible{let _=r.set_invisible(&mut p,false,now);}}r.peers.insert(id,p);}}if let Some(id)=r.peers.keys().next().copied(){if let Some(p)=r.peers.remove(&id){let _=r.push_teams(&p,now);r.peers.insert(id,p);}}}});}});
 eprintln!("Isolated Rust game test on {local_addr}; isolated player saves only; test heartbeat={publish}; capacity={capacity}; live metadata={live_mode}");
 let reporter=if publish{let c=ctx.clone();Some(thread::spawn(move||{let mut next=Instant::now();while !stopping(){if Instant::now()>=next{let n=match c.runtime.call(|r|r.peers.values().filter(|p|p.initialized).count() as u32){Ok(n)=>n,Err(_)=>break};if let Ok(t)=unix(){if c.pf.report_test(&name,n,MAX_CLIENTS as u32,t as u64,true).is_err(){eprintln!("PlayFab test heartbeat failed");}}next=Instant::now()+Duration::from_secs(20);}thread::sleep(Duration::from_millis(200));}if let Ok(t)=unix(){let _=c.pf.report_test(&name,0,MAX_CLIENTS as u32,t as u64,false);}}))}else{None};let social_worker=if social{let c=ctx.clone();Some(thread::spawn(move||{
 let mut next=Instant::now();while !stopping(){
  let started=c.started;let (account,accounts)=match c.runtime.call(move|r|{let a=r.history.pop_at(started.elapsed().as_secs_f64());let p=if Instant::now()>=next{Some(revoked_state::social::presence(r.peers.values().filter(|p|p.initialized&&p.kick_at.is_none()).map(|p|p.identity.id())))}else{None};(a,p)}){Ok(v)=>v,Err(_)=>break};
  if let Some(a)=account{let success=unix().ok().is_some_and(|t|c.pf.test_last_played(&a,t as u64).is_ok());if !success{eprintln!("PlayFab private history unavailable");}let started=c.started;let _=c.runtime.call(move|r|if success{r.history.mark(&a,started.elapsed().as_secs_f64());}else{r.history.retry(&a,started.elapsed().as_secs_f64());});}
  if let Some(p)=accounts{if live_mode{match c.pf.live_config(&config_account,port){Ok(v)=>{let vn=v.name.clone();let vc=v.capacity;let vr=v.revision;let changed=c.runtime.call(move|r|{let changed=r.name!=vn||r.capacity!=vc||r.revision!=vr;if r.name!=vn||r.capacity!=vc{r.name=vn;r.capacity=vc;for peer in r.peers.values_mut(){peer.list_sig.clear();}}r.revision=vr;changed}).unwrap_or(false);if changed{c.capacity.store(vc,Ordering::Release);}if changed{eprintln!("PlayFab LIVE config applied: revision={}, capacity={}",v.revision,v.capacity);}if changed||!config_cache.is_file(){if let Err(e)=revoked_state::playfab::save_live_cache(&config_cache,&title,port,&v){eprintln!("PlayFab config cache write failed: {:?}",e.kind());}}},Err(e)=>eprintln!("PlayFab live config refresh failed: {:?}; keeping last valid revision",e)}}let (recovery_name,capacity)=match c.runtime.call(|r|(r.name.clone(),r.capacity)){Ok(v)=>v,Err(_)=>break};if let Ok(t)=unix(){if c.pf.test_presence(&p,t as u64).is_err(){eprintln!("PlayFab private presence unavailable");}if capacity>0&&c.pf.recovery_stats(&recovery_name,port,p.len() as u32,capacity as u32,t as u64,true).is_err(){eprintln!("PlayFab recovery heartbeat unavailable");}}next=Instant::now()+Duration::from_secs(20);}
  thread::sleep(Duration::from_millis(200));
 }if let Ok(t)=unix(){let _=c.pf.test_presence(&[],t as u64);if let Ok((name,capacity))=c.runtime.call(|r|(r.name.clone(),r.capacity)){if capacity>0{let _=c.pf.recovery_stats(&name,port,0,capacity as u32,t as u64,false);}}}
 }))}else{None};let active=Arc::new(AtomicUsize::new(0));
 listener.set_nonblocking(true)?;
 while !stopping(){match listener.accept(){Ok((stream,_))=>{if active.fetch_add(1,Ordering::AcqRel)>=ctx.capacity.load(Ordering::Acquire){active.fetch_sub(1,Ordering::AcqRel);continue;}let permit=Permit(active.clone());let ctx=ctx.clone();if let Err(e)=thread::Builder::new().name("test-reader".into()).spawn(move||{let _permit=permit;if let Err(e)=session_thread(stream,ctx){eprintln!("NET connection closed: {:?}: {e}",e.kind());}}){eprintln!("NET reader start failed: {e}");thread::sleep(Duration::from_millis(50));}},Err(e) if e.kind()==io::ErrorKind::WouldBlock=>thread::sleep(Duration::from_millis(10)),Err(e) if matches!(e.kind(),io::ErrorKind::Interrupted|io::ErrorKind::ConnectionAborted)=>continue,Err(e)=>return Err(e.into())}}
 drop(listener);drop(control);if let Some(h)=social_worker{let _=h.join();}if let Some(h)=reporter{let _=h.join();}let _=save_handle.join();let _=rate_handle.join();
 let started=ctx.started;let pending=ctx.runtime.call(move|r|{let now=started.elapsed().as_secs_f64();let ids:Vec<_>=r.peers.keys().copied().collect();for id in ids{r.disconnect(id,now);}r.capture_active(now);r.saves.pending_shared()});ctx.runtime.stop.store(true,Ordering::Release);let _=tick_handle.join();let pending=pending?;
 if let Some((_,data))=pending{store::atomic_write_serializable(&save_path,&data)?;}Ok(())
}

#[cfg(test)]mod network_pressure_tests{use super::*;#[test]fn motion_cannot_fill_reliable_queue(){let listener=TcpListener::bind("127.0.0.1:0").unwrap();let _client=TcpStream::connect(listener.local_addr().unwrap()).unwrap();let (sock,_)=listener.accept().unwrap();let (tx,rx)=mpsc::sync_channel(OUT_QUEUE);let out=Out{tx,priority:None,chat_tx:None,chat_bytes:Arc::new(AtomicUsize::new(0)),chat_owner:Arc::new(AtomicUsize::new(0)),socket:Arc::new(sock),pending:Arc::new(AtomicUsize::new(0)),bytes:Arc::new(AtomicUsize::new(0)),skipped:Arc::new(AtomicUsize::new(0))};let msg=vec![vec![1,2]];for _ in 0..1000{out.send_optional(msg.clone(),1.);}assert_eq!(out.pending.load(Ordering::Acquire),OPTIONAL_BACKLOG);assert_eq!(out.skipped.load(Ordering::Acquire),1000-OPTIONAL_BACKLOG);out.send(msg,1.).unwrap();assert_eq!(rx.try_iter().count(),OPTIONAL_BACKLOG+1);}}

#[cfg(test)]mod byte_budget_tests{use super::*;#[test]fn byte_reservation_is_bounded(){let n=AtomicUsize::new(0);assert!(reserve_bytes(&n,MAX_PENDING_BYTES,MAX_PENDING_BYTES));assert!(!reserve_bytes(&n,1,MAX_PENDING_BYTES));n.fetch_sub(MAX_PENDING_BYTES,Ordering::AcqRel);assert!(reserve_bytes(&n,64,OPTIONAL_PENDING_BYTES));assert!(!reserve_bytes(&n,OPTIONAL_PENDING_BYTES,OPTIONAL_PENDING_BYTES));assert_eq!(n.load(Ordering::Acquire),64);}#[test]fn optional_bytes_do_not_consume_reliable_reserve(){let n=AtomicUsize::new(OPTIONAL_PENDING_BYTES);assert!(!reserve_bytes(&n,1,OPTIONAL_PENDING_BYTES));assert!(reserve_bytes(&n,1,MAX_PENDING_BYTES));}}

#[cfg(test)]mod fanout_pressure_tests{use super::*;#[test]fn eighty_independent_queues_preserve_reliable_order(){let listener=TcpListener::bind("127.0.0.1:0").unwrap();let mut peers=Vec::new();for _ in 0..80{let client=TcpStream::connect(listener.local_addr().unwrap()).unwrap();let(sock,_)=listener.accept().unwrap();let(tx,rx)=mpsc::sync_channel(OUT_QUEUE);let out=Out{tx,priority:None,chat_tx:None,chat_bytes:Arc::new(AtomicUsize::new(0)),chat_owner:Arc::new(AtomicUsize::new(0)),socket:Arc::new(sock),pending:Arc::new(AtomicUsize::new(0)),bytes:Arc::new(AtomicUsize::new(0)),skipped:Arc::new(AtomicUsize::new(0))};peers.push((client,out,rx));}let msg=vec![vec![1,2,3]];for _ in 0..100{for(_,out,_)in &peers{out.send_optional(msg.clone(),1.);}}for(_,out,rx)in &peers{assert_eq!(out.pending.load(Ordering::Acquire),2);assert_eq!(out.skipped.load(Ordering::Acquire),98);out.send(vec![vec![5,6]],2.).unwrap();let batches:Vec<_>=rx.try_iter().collect();assert_eq!(batches.len(),3);let(_,messages)=wire::unbatch(&batches[2].frames[0][4..]).unwrap();assert_eq!(messages,vec![&[5u8,6][..]]);for batch in batches{out.bytes.fetch_sub(batch.bytes,Ordering::AcqRel);out.pending.fetch_sub(1,Ordering::AcqRel);}assert_eq!(out.pending.load(Ordering::Acquire),0);assert_eq!(out.bytes.load(Ordering::Acquire),0);}}}

#[cfg(test)]mod object_lifecycle_tests{use super::*;
 fn msg(kind:&str,id:u32)->Vec<u8>{wire::message(kind,&wire::varuint(id.into()))}
 #[test]fn destroy_only_once_and_only_for_known_observer(){let mut a=WireLife::default();let mut b=WireLife::default();let spawn=msg("Mirror.SpawnMessage",32);let destroy=msg("Mirror.ObjectDestroyMessage",32);assert!(a.allow(&spawn));assert!(!a.allow(&spawn));assert!(!b.allow(&destroy));assert!(a.allow(&destroy));assert!(!a.allow(&destroy));assert!(a.allow(&spawn));assert!(a.allow(&destroy));}
 #[test]fn late_player_rpc_cannot_resurrect_retired_identity(){let mut l=WireLife::default();let mut payload=wire::varuint(25);payload.extend([1,0x60,0x14]);let rpc=wire::message("Mirror.RpcMessage",&payload);assert!(!l.allow(&rpc));assert!(l.allow(&msg("Mirror.SpawnMessage",25)));assert!(l.allow(&rpc));assert!(l.allow(&msg("Mirror.ObjectDestroyMessage",25)));assert!(!l.allow(&rpc));assert!(l.allow(&msg("Mirror.SpawnMessage",26)));assert!(!l.allow(&rpc));}
 #[test]fn hide_reenter_and_world_proxy_traffic(){let mut l=WireLife::default();let spawn=msg("Mirror.SpawnMessage",17000);let hide=msg("Mirror.ObjectHideMessage",17000);assert!(l.allow(&spawn));assert!(l.allow(&hide));assert!(!l.allow(&msg("Mirror.ObjectDestroyMessage",17000)));assert!(l.allow(&spawn));assert!(l.allow(&msg("Mirror.ObjectDestroyMessage",17000)));assert!(l.allow(&msg("Mirror.EntityStateMessage",1000000)));}
}

#[cfg(test)]mod tracked_writer_tests{use super::*;
 #[test]fn filtered_frames_preserve_lifecycle_and_actual_trace(){let listener=TcpListener::bind("127.0.0.1:0").unwrap();let mut client=TcpStream::connect(listener.local_addr().unwrap()).unwrap();client.set_read_timeout(Some(Duration::from_secs(1))).unwrap();let(mut server,_)=listener.accept().unwrap();let started=Instant::now();let stats=LinkStats::default();let mut life=WireLife::default();let s=wire::message("Mirror.SpawnMessage",&wire::varuint(42));let d=network_wire::remove(42,true);let unknown=network_wire::remove(43,true);let frames=transport::frames(&[&unknown,&s,&d,&d],0.).unwrap();for f in frames{write_tracked(&mut server,f,started,&stats,false,&mut life,1).unwrap();}let bytes=transport::read_frame(&mut client).unwrap().unwrap();let(_,msgs)=wire::unbatch(&bytes).unwrap();assert_eq!(msgs,vec![s.as_slice(),d.as_slice()]);assert_eq!(stats.stale_objects.load(Ordering::Relaxed),2);let trace=stats.recent.lock().unwrap();assert_eq!(trace.len(),2);assert_eq!(trace[1].2,Some(42));assert_eq!(trace[1].1,44385);}
}

#[cfg(test)]mod relay_radius_tests{use super::*;#[test]fn python_radius(){assert!(relay_near([0.,1.,0.],[150.,40.,0.]));assert!(!relay_near([0.,1.,0.],[151.,1.,0.]));}}

#[cfg(test)]mod python_chat_delivery_tests{use super::*;#[test]fn duplicate_chat_priority_after_spawn(){let listener=TcpListener::bind("127.0.0.1:0").unwrap();let _c=TcpStream::connect(listener.local_addr().unwrap()).unwrap();let(sock,_)=listener.accept().unwrap();let(tx,rx)=mpsc::sync_channel(OUT_QUEUE);let(ct,cr)=mpsc::channel();let out=Out{tx,priority:None,chat_tx:Some(ct),chat_bytes:Arc::new(AtomicUsize::new(0)),chat_owner:Arc::new(AtomicUsize::new(0)),socket:Arc::new(sock),pending:Arc::new(AtomicUsize::new(0)),bytes:Arc::new(AtomicUsize::new(0)),skipped:Arc::new(AtomicUsize::new(0))};let msg=vec![1,2,3];out.chat(9,msg.clone(),1.).unwrap();assert!(rx.try_recv().is_ok());assert!(cr.try_recv().is_err());out.chat_owner.store(9,Ordering::Release);for _ in 0..100{out.chat(9,msg.clone(),2.).unwrap();}for _ in 0..100{let f=cr.try_recv().unwrap();assert_eq!(wire::unbatch(&f[4..]).unwrap().1,vec![msg.as_slice()]);}assert!(cr.try_recv().is_err());}}

#[cfg(test)]mod restored_apk_proof_tests{use super::*;#[test]fn valid_session_digest(){let d="a".repeat(64);let v=(d.clone(),120.);assert!(Runtime::apk_proof_matches(Some(&v),&d,1.));assert!(!Runtime::apk_proof_matches(Some(&v),&d,120.));assert!(!Runtime::apk_proof_matches(None,&d,1.));assert!(!Runtime::apk_proof_matches(Some(&v),&"b".repeat(64),1.));assert!(!Runtime::apk_proof_valid(&"A".repeat(64)));assert!(!Runtime::apk_proof_valid("abc"));}}

#[cfg(test)]mod scoped_players_tests{use super::*;#[test]fn out_of_scope_retires_and_reentry_admits_once(){let mut known=BTreeSet::new();let mut life=WireLife::default();let spawn=wire::message("Mirror.SpawnMessage",&wire::varuint(2));let destroy=network_wire::remove(2,true);for _ in 0..5{let next=player_scope(1,[0.;3],&[(1,[0.;3]),(2,[100.,0.,0.])],&known);assert_eq!(next.difference(&known).copied().collect::<Vec<_>>(),vec![2]);assert!(life.allow(&spawn));known=next;assert_eq!(player_scope(1,[0.;3],&[(2,[149.,0.,0.])],&known),known);let next=player_scope(1,[0.;3],&[(2,[151.,0.,0.])],&known);assert!(next.is_empty());assert!(life.allow(&destroy));assert!(!life.allow(&destroy));known=next;assert!(player_scope(1,[0.;3],&[(2,[149.,0.,0.])],&known).is_empty());}}}

#[cfg(test)] mod apk_session_renewal_tests {
 use super::*;
 #[test] fn active_session_survives_initial_expiry(){
  let proof="a".repeat(64);let mut stored=(proof.clone(),300.);
  assert!(Runtime::apk_renew_proof(Some(&mut stored),&proof,299.));
  assert_eq!(stored.1,599.);
  assert!(Runtime::apk_renew_proof(Some(&mut stored),&proof,350.));
  assert_eq!(stored.1,650.);
 }
 #[test] fn bad_or_expired_proof_never_renews(){
  let proof="a".repeat(64);let mut stored=(proof.clone(),300.);
  assert!(!Runtime::apk_renew_proof(Some(&mut stored),&"b".repeat(64),10.));
  assert_eq!(stored.1,300.);
  assert!(!Runtime::apk_renew_proof(Some(&mut stored),&proof,300.));
  assert_eq!(stored.1,300.);
  assert!(!Runtime::apk_renew_proof(None,&proof,1.));
 }
}

static LUCKY_OPENED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

static WHEEL: std::sync::Mutex<[f64;5]> = std::sync::Mutex::new([0.;5]);
const WHEEL_ID: u32 = 1000005;
const WHEEL_TURNS: f64 = 3.;
const WHEEL_OFF: f64 = 120.;
static LUCKY_SEATED: std::sync::Mutex<std::collections::BTreeSet<u32>> = std::sync::Mutex::new(std::collections::BTreeSet::new());
const WHEEL_DIR: f64 = -1.;
const WHEEL_LAYOUT: [u32;24] = [1,5,1,3,1,5,1,10,1,3,1,5,1,3,1,10,1,3,1,5,1,3,1,20];
fn wheel_seg(n:u32,seed:f64)->f64{
 let idx:Vec<usize>=(0..24).filter(|&i|WHEEL_LAYOUT[i]==n).collect();
 if idx.is_empty(){return 0.;}
 let i=idx[((seed*1000.) as usize)%idx.len()];
 eprintln!("WHEEL_CAL n={} idx={}",n,i);
 ((WHEEL_DIR*(i as f64)*15.+WHEEL_OFF)%360.+360.)%360.
}
static LUCKY_T: std::sync::Mutex<(f64,i32)> = std::sync::Mutex::new((0.,0));
const WIN_SLOT:u8=5;
// WHEEL_FIX150
// WHEEL_FINAL
// HG_SLOW
static LAST_BAG: std::sync::Mutex<std::collections::BTreeMap<u32,[f64;3]>> = std::sync::Mutex::new(std::collections::BTreeMap::new());

// HP_REGEN

// VITALS_HPBAR

// COLD_PROTECTION

// GUN_STRUCT_DMG

//TURRET2

//TURRET3

/*BOOMORIG*/thread_local!{static BOOMS:std::cell::RefCell<(std::collections::HashMap<u32,(u32,String)>,Vec<[f64;3]>)>=std::cell::RefCell::new(Default::default());}
