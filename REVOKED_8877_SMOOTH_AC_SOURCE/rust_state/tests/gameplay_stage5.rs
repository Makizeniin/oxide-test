use revoked_state::{gameplay::{Game,Outcome},session::{Action,Command,Move},world::Entity};
use std::{path::Path,sync::Arc};
fn game()->Game{Game::open(&Path::new(env!("CARGO_MANIFEST_DIR")).join("..")).unwrap()}
fn cmd(a:Action)->Command{Command{owner:1,action:a}}
#[test]fn local_loop(){let mut g=game();assert_eq!(g.world.len(),4168);let mut p=g.spawn_local(1,0,0.).unwrap();assert!(g.dispatch(&mut p,cmd(Action::Equip(0)),0.).is_err());g.dispatch(&mut p,cmd(Action::Ready),0.).unwrap();let pos=p.position;let m=Move{state:1,position:[pos[0]+0.1,pos[1],pos[2]],direction:[1.,0.,0.],velocity:[1.,0.,0.],yaw:0.};g.dispatch(&mut p,cmd(Action::Move(m.clone())),0.1).unwrap();let mut bad=m;bad.position[0]+=100.;assert!(g.dispatch(&mut p,cmd(Action::Move(bad)),0.2).is_err());let id=g.world.insert(Entity::new(Arc::from("tree"),Arc::from("test-tree"),p.position,10.)).unwrap();assert_eq!(g.dispatch(&mut p,cmd(Action::Harvest(id)),1.).unwrap(),Outcome::Harvest{amount:4,item:"log".into(),depleted:true});assert!(g.dispatch(&mut p,cmd(Action::Harvest(id)),2.).is_err());g.dispatch(&mut p,cmd(Action::Craft("plank".into(),2,-1)),2.).unwrap();assert_eq!(g.craft_tick(&mut p,3.).unwrap(),Some(1));assert_eq!(g.craft_tick(&mut p,4.).unwrap(),Some(1));assert_eq!(p.slots.values().filter(|i|i.name=="plank").map(|i|i.amount).sum::<u32>(),2);let snap=p.snapshot(4.).unwrap();let q=g.restore_local(2,0,5.,&snap).unwrap();assert_eq!(p.slots,q.slots);assert_eq!(p.position,q.position);assert_eq!(g.world.tick(901000,20),vec![revoked_state::world::Event::Respawn(id)]);}
#[test]fn ore_fraction_and_rate(){let mut g=game();g.rate=2.;let mut p=g.spawn_local(1,0,0.).unwrap();g.dispatch(&mut p,cmd(Action::Ready),0.).unwrap();let id=g.world.insert(Entity::new(Arc::from("ore"),Arc::from("stone_ore.prefab"),p.position,20.)).unwrap();assert_eq!(g.dispatch(&mut p,cmd(Action::Harvest(id)),1.).unwrap(),Outcome::Harvest{amount:6,item:"stone".into(),depleted:false});assert!(g.dispatch(&mut p,cmd(Action::Harvest(id)),1.1).is_err());assert_eq!(g.dispatch(&mut p,cmd(Action::Harvest(id)),2.).unwrap(),Outcome::Harvest{amount:26,item:"stone".into(),depleted:true});}
#[test]fn starter_spawn_wire(){let g=game();let mut p=g.spawn_local(1,0,0.).unwrap();p.position=[10.,20.,30.];let v=revoked_state::spawn_wire::Visuals::open(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../01_SURVIVAL_1X_7778/world_manifest.json")).unwrap();let packet=revoked_state::spawn_wire::spawn_message(&p,"ABC123","Test",true,&v).unwrap();let hex=packet.iter().map(|b|format!("{b:02x}")).collect::<Vec<_>>().join("");assert_eq!(hex,include_str!("fixtures/spawn_starter.hex").trim());}

#[test]fn research_cost_prerequisite_persistence(){
 let mut g=game();let mut p=g.spawn_local(1,0,0.).unwrap();
 g.dispatch(&mut p,cmd(Action::Ready),0.).unwrap();
 p.slots.insert(0,g.catalog.item("scrap",100,-1).unwrap());
 let before=p.slots.clone();
 assert!(g.dispatch(&mut p,cmd(Action::Research("pickaxe".into())),1.).is_err());assert_eq!(p.slots,before);
 assert_eq!(g.dispatch(&mut p,cmd(Action::Research("building.hammer".into())),1.).unwrap(),Outcome::Researched);
 assert_eq!(p.slots[&0].amount,50);assert!(p.learned.contains("building.hammer"));
 assert!(g.dispatch(&mut p,cmd(Action::Research("building.hammer".into())),2.).is_err());assert_eq!(p.slots[&0].amount,50);
 assert_eq!(g.dispatch(&mut p,cmd(Action::Research("pickaxe".into())),2.).unwrap(),Outcome::Researched);
 assert!(!p.slots.contains_key(&0));
 assert!(g.dispatch(&mut p,cmd(Action::Research("axe".into())),3.).is_err());assert!(!p.learned.contains("axe"));
 let saved=p.snapshot(3.).unwrap();let restored=g.restore_local(2,0,4.,&saved).unwrap();assert_eq!(restored.learned,p.learned);
 let wire=revoked_state::network_wire::NetworkWire::open(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../01_SURVIVAL_1X_7778")).unwrap();assert!(!wire.blueprints(&restored).unwrap().is_empty());
}

#[test]fn craft_skin_survives_queue_and_save(){let mut g=game();let mut p=g.spawn_local(1,0,0.).unwrap();g.dispatch(&mut p,cmd(Action::Ready),0.).unwrap();p.slots.insert(0,g.catalog.item("log",100,-1).unwrap());g.dispatch(&mut p,cmd(Action::Craft("plank".into(),1,17)),1.).unwrap();assert_eq!(p.queue.jobs()[0].skin,17);assert_eq!(g.craft_tick(&mut p,3.).unwrap(),Some(1));assert!(p.slots.values().any(|i|i.name=="plank"&&i.skin==17));let restored=g.restore_local(2,0,4.,&p.snapshot(3.).unwrap()).unwrap();assert_eq!(p.slots,restored.slots);}
