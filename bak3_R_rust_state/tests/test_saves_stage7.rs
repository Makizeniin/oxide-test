use revoked_state::{gameplay::Game,store,test_saves::TestSaves,session::{Action,Command}};
use std::path::Path;
fn game()->Game{Game::open(&Path::new(env!("CARGO_MANIFEST_DIR")).join("..")).unwrap()}
#[test]
fn reconnect_and_restart_restore_inventory(){
 let mut g=game();let d=tempfile::tempdir().unwrap();let path=d.path().join("rust_test_players_v1.json");
 let mut s=TestSaves::open(&path).unwrap();let mut p=g.spawn_local(1,0,0.).unwrap();
 g.dispatch(&mut p,Command{owner:1,action:Action::Ready},0.).unwrap();
 p.slots.insert(0,g.catalog.item("log",10,-1).unwrap());
 g.dispatch(&mut p,Command{owner:1,action:Action::Craft("plank".into(),2,-1)},1.).unwrap();
 s.capture("abc123",&p,1.1).unwrap();let (rev,data)=s.pending().unwrap();store::atomic_write(&path,&data).unwrap();s.acknowledge(rev);assert!(s.pending().is_none());
 let s=TestSaves::open(&path).unwrap();let q=g.restore_local(2,0,100.,s.get("ABC123").unwrap().unwrap()).unwrap();assert_eq!(p.slots,q.slots);assert_eq!(p.position,q.position);assert_eq!(q.queue.jobs().len(),1);assert_eq!(q.queue.jobs()[0].amount,2);assert!(s.get("DEF456").unwrap().is_none());
}
#[test]
fn stale_write_ack_does_not_clear_newer_save(){
 let g=game();let mut p=g.spawn_local(1,0,0.).unwrap();let mut s=TestSaves::default();s.capture("ABC123",&p,1.).unwrap();let (old,_)=s.pending().unwrap();
 p.slots.insert(0,g.catalog.item("log",10,-1).unwrap());s.capture("ABC123",&p,2.).unwrap();s.acknowledge(old);let (new,_)=s.pending().unwrap();assert!(new>old);s.acknowledge(new);assert!(s.pending().is_none());
}
#[test]
fn production_or_corrupt_save_is_rejected(){
 let d=tempfile::tempdir().unwrap();let path=d.path().join("players.json");std::fs::write(&path,r#"{"ABC":{"coins":5}}"#).unwrap();assert!(TestSaves::open(&path).is_err());assert_eq!(std::fs::read_to_string(&path).unwrap(),r#"{"ABC":{"coins":5}}"#);std::fs::write(&path,"{").unwrap();assert!(TestSaves::open(&path).is_err());
}
