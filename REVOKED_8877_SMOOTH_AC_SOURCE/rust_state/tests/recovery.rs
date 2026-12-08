use revoked_state::{gameplay::Game,network_wire::NetworkWire,session::{self,Action,Command,Move}};
use revoked_core::{wire::{self,Reader},crafting::Slots};
use std::path::{Path,PathBuf};
fn root()->PathBuf{Path::new(env!("CARGO_MANIFEST_DIR")).join("..")}
fn command(c:u8,h:u16,p:&[u8])->Vec<u8>{let mut b=wire::varuint(1);b.push(c);b.extend(h.to_le_bytes());b.extend(wire::blob(Some(p)).unwrap());wire::message("Mirror.CommandMessage",&b)}
#[test]fn recovery_console_and_aim_decode(){let msg=command(4,17347,&wire::string(Some("/help")).unwrap());assert_eq!(session::command(&msg,1).unwrap().action,Action::Console("/help".into()));assert!(session::command(&msg,2).is_err());assert_eq!(session::command(&command(12,48268,&[1]),1).unwrap().action,Action::Aim(true));assert!(session::command(&command(12,48268,&[2]),1).is_err());}
#[test]fn item_property_not_replacement(){let g=Game::open(&root()).unwrap();let w=NetworkWire::open(&root().join("01_SURVIVAL_1X_7778")).unwrap();let mut before=Slots::new();before.insert(24,g.catalog.item("stone.hatchet",1,-1).unwrap());let mut after=before.clone();after.get_mut(&24).unwrap().durability-=1.;let out=w.slot_delta(1,&before,&after).unwrap();assert_eq!(out.len(),1);let mut r=Reader::new(&out[0]);r.array::<2>().unwrap();r.uint().unwrap();r.array::<1>().unwrap();assert_eq!(u16::from_le_bytes(r.array::<2>().unwrap()),53756);}
#[test]fn static_atlas_and_batched_move(){let mut g=Game::open(&root()).unwrap();assert!(g.scene.len()>300);let mut p=g.spawn_local(1,0,0.).unwrap();g.dispatch(&mut p,Command{owner:1,action:Action::Ready},0.).unwrap();let start=p.position;for i in 1..=20{let x=start[0]+i as f64*0.1;let ground=g.terrain.height(x,start[2]).unwrap();g.dispatch(&mut p,Command{owner:1,action:Action::Move(Move{state:1,position:[x,ground+0.3,start[2]],direction:[1.,0.,0.],velocity:[2.,0.,0.],yaw:90.})},0.05).unwrap();}let x=start[0]+100.;let ground=g.terrain.height(x,start[2]).unwrap();assert!(g.dispatch(&mut p,Command{owner:1,action:Action::Move(Move{state:1,position:[x,ground+0.3,start[2]],direction:[1.,0.,0.],velocity:[2.,0.,0.],yaw:90.})},0.1).is_err());}

#[test]
fn solo_placement_workbench_and_deployables_roundtrip(){
 use revoked_state::{building::Placement,network_wire::NetworkWire};
 let root=root();let mut g=Game::open(&root).unwrap();let mut p=g.spawn_local(1,0,0.).unwrap();let wire=NetworkWire::open(&root.join("01_SURVIVAL_1X_7778")).unwrap();
 let base=p.position;let req=Placement{index:-1,pos:[base[0],base[1]+4.,base[2]],yaw:0.,target:0,rot:Some([0.6,0.,0.,0.8])};
 p.slots.insert(24,g.catalog.item("workbench",1,-1).unwrap());let id=g.place_building(&mut p,"ABC",req.clone()).unwrap();let obj=g.world.get(id).unwrap();assert_eq!(obj.prefab.as_ref(),"Resources/deployable/workbench.prefab");assert_eq!(obj.position,req.pos);assert_eq!(obj.rot,req.rot);assert!(!p.slots.contains_key(&24));assert!(wire.entity(obj).is_ok());
 assert!(wire.rpc(1,"Oxide.PlayerInteraction$$RpcShowTechTreeUI",&[]).is_ok());
 assert!(wire.rpc(1,"PlayerBlueprints$$RpcSetPurchasedItems",&[revoked_core::wire::Value::Strings(Some(g.catalog.items.keys().cloned().map(Some).collect()))]).is_ok());
 p.slots.insert(24,g.catalog.item("workbench",1,-1).unwrap());assert!(g.place_building(&mut p,"ABC",req.clone()).is_err());assert_eq!(p.slots[&24].amount,1);
 for (n,prefab) in [("storage.box","storage_box"),("campfire","campfire"),("wooden.door","door_wood"),("high.wooden.wall","high_wooden_wall")]{p.slots.insert(24,g.catalog.item(n,1,-1).unwrap());let id=g.place_building(&mut p,"ABC",req.clone()).unwrap();assert!(g.world.get(id).unwrap().prefab.ends_with(&format!("/{prefab}.prefab")));assert!(wire.entity(g.world.get(id).unwrap()).is_ok());}
 let containers=g.special.snapshot(&g.world,0.);let buildings=g.buildings.snapshot();let mut fresh=Game::open(&root).unwrap();fresh.special.restore(&mut fresh.world,&fresh.catalog,&containers).unwrap();fresh.buildings.restore(&mut fresh.world,&buildings).unwrap();assert!(fresh.world.iter().any(|e|e.prefab.ends_with("/workbench.prefab")&&e.rot==req.rot&&e.position==req.pos));assert_eq!(fresh.buildings.snapshot(),buildings);
}
#[test]
fn solo_placement_client_snapped_height_and_resource_cost(){
 use revoked_state::building::Placement;
 let mut g=Game::open(&root()).unwrap();let mut p=g.spawn_local(1,0,0.).unwrap();p.slots.insert(24,g.catalog.item("building.plan",1,-1).unwrap());p.slots.insert(0,g.catalog.item("log",100,-1).unwrap());let [x,y,z]=p.position;let pos=[x,y+5.,z];let req=Placement{index:4,pos,yaw:90.,target:0,rot:None};let id=g.place_building(&mut p,"ABC",req.clone()).unwrap();assert_eq!(g.world.get(id).unwrap().position,pos);assert_eq!(p.slots[&0].amount,80);assert!(g.place_building(&mut p,"ABC",req).is_err());assert_eq!(p.slots[&0].amount,80);
}
#[test]
fn normal_sprint_burst_and_small_ground_mismatch(){
 let mut g=Game::open(&root()).unwrap();let mut p=g.spawn_local(1,0,0.).unwrap();g.dispatch(&mut p,Command{owner:1,action:Action::Ready},0.).unwrap();let [x,_,z]=p.position;
 for i in 1..=36{let x=x+i as f64*0.17;let y=g.terrain.height(x,z).unwrap();let m=Move{state:2,position:[x,y+0.3,z],direction:[1.,0.,0.],velocity:[6.,0.,0.],yaw:90.};g.dispatch(&mut p,Command{owner:1,action:Action::Move(m)},0.8).unwrap();}
 let [x,_,z]=p.position;let y=g.terrain.height(x,z).unwrap();let m=Move{state:7,position:[x,y-0.9,z],direction:[0.;3],velocity:[0.;3],yaw:0.};g.dispatch(&mut p,Command{owner:1,action:Action::Move(m)},0.9).unwrap();
}
