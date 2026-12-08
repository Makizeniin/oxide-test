use revoked_state::{gameplay::Game,game_items,virtual_shop::Shop,network_wire::NetworkWire,session::{self,Action,Command}};
use revoked_core::wire;
use std::path::{Path,PathBuf};
fn root()->PathBuf{Path::new(env!("CARGO_MANIFEST_DIR")).join("..")}
fn game()->Game{Game::open(&root()).unwrap()}
#[test]fn virtual_store_trusted_catalog(){let g=game();let mut p=g.spawn_local(1,0,0.).unwrap();p.coins=20;let f=tempfile::NamedTempFile::new().unwrap();std::fs::write(f.path(),r#"{"log":{"amount":500,"price":10}}"#).unwrap();let s=Shop::open(f.path(),&g.catalog).unwrap();let old=p.slots.clone();assert!(s.buy(&mut p,&g.catalog,"log",1).is_err());assert_eq!(p.coins,20);assert_eq!(p.slots,old);s.buy(&mut p,&g.catalog,"log",10).unwrap();assert_eq!(p.coins,10);assert_eq!(p.slots.values().filter(|i|i.name=="log").map(|i|i.amount).sum::<u32>(),500);let saved=p.snapshot(1.).unwrap();assert_eq!(g.restore_local(2,0,2.,&saved).unwrap().coins,10);let w=NetworkWire::open(&root().join("01_SURVIVAL_1X_7778")).unwrap();assert!(w.balance(&p).is_ok());}
#[test]
fn selected_game_item_refill_is_atomic() {
    let game = game();
    let catalog = &game.catalog;
    let mut player = game.spawn_local(1, 0, 0.).unwrap();
    let bow = i64::from(catalog.items["wooden.bow"].id);
    player.slots.insert(24, catalog.item("wooden.bow", 1, -1).unwrap());
    player.slots.insert(1, catalog.item("arrow", 2, -1).unwrap());
    let before = player.slots.clone();
    assert!(game_items::reload(&mut player, catalog, bow + 1, true).is_err());
    assert_eq!(player.slots, before);
    assert!(game_items::reload(&mut player, catalog, bow, false).unwrap());
    assert!(player.learned.is_empty());
    assert_eq!(player.slots[&24].ammo, 1);
    assert_eq!(player.slots[&1].amount, 1);
    assert!(!game_items::reload(&mut player, catalog, bow, false).unwrap());
    assert_eq!(player.slots[&1].amount, 1);

    let revolver = i64::from(catalog.items["revolver"].id);
    player.slots.insert(24, catalog.item("revolver", 1, -1).unwrap());
    player.slots.insert(2, catalog.item("44.bullet", 2, -1).unwrap());
    let before = player.slots.clone();
    assert!(!game_items::reload(&mut player, catalog, revolver, false).unwrap());
    assert_eq!(player.slots, before);
    player.learned.insert("44.bullet".into());
    assert!(game_items::reload(&mut player, catalog, revolver, false).unwrap());
    assert_eq!(player.slots[&24].ammo, 2);
    assert!(!player.slots.contains_key(&2));
}
#[test]fn respawn_owner_and_state(){let mut g=game();let mut p=g.spawn_local(1,0,0.).unwrap();g.dispatch(&mut p,Command{owner:1,action:Action::Ready},0.).unwrap();let id=g.special.spawn_owned(&mut g.world,"sleeping_bag",p.position,0.,"A").unwrap();assert!(g.special.bag_position(&g.world,id,"B").is_none());let pos=g.special.bag_position(&g.world,id,"A").unwrap();assert!(g.respawn_local(&mut p,2,pos,1.).is_err());assert!(!g.landed(&mut p,1.));let old=p.slots.clone();p.health=0.;g.respawn_local(&mut p,2,pos,2.).unwrap();assert_eq!(p.id,2);assert_eq!(p.health,100.);assert_eq!(p.slots,old);assert!(g.dispatch(&mut p,Command{owner:1,action:Action::Ready},2.).is_err());assert!(g.dispatch(&mut p,Command{owner:2,action:Action::Ready},2.).is_ok());let saved=g.special.snapshot(&g.world,2.);let mut h=game();h.special.restore(&mut h.world,&h.catalog,&saved).unwrap();let id=*h.special.boxes.iter().find(|(_,b)|b.panel=="sleepingbag").unwrap().0;assert_eq!(h.special.bag_position(&h.world,id,"A"),Some(pos));assert!(h.special.bag_position(&h.world,id,"B").is_none());}
#[test]fn respawn_and_info_protocol(){fn msg(c:u8,h:u16,p:&[u8])->Vec<u8>{let mut b=wire::varuint(7);b.push(c);b.extend(h.to_le_bytes());b.extend(wire::blob(Some(p)).unwrap());wire::message("Mirror.CommandMessage",&b)}let raw=msg(4,20897,&wire::varuint(12345));assert_eq!(session::command_owner(&raw),Some(7));assert_eq!(session::command(&raw,7).unwrap().action,Action::Respawn(Some(12345)));assert!(session::command(&raw,8).is_err());let bad=msg(5,59084,&f32::NAN.to_le_bytes());assert!(session::command(&bad,7).is_err());}
#[test]fn parked_transport_and_seat_packets(){let mut g=game();let p=g.spawn_local(1,0,0.).unwrap();let id=g.special.spawn_owned(&mut g.world,"buggy",p.position,0.,"A").unwrap();assert!(g.special.parked(id));assert!(g.special.accessible(&g.world,id,p.position));let w=NetworkWire::open(&root().join("01_SURVIVAL_1X_7778")).unwrap();assert!(w.entity(g.world.get(id).unwrap()).is_ok());assert!(w.seat_state(1,Some(id)).is_ok());assert!(w.seat_state(1,None).is_ok());assert!(w.rpc(1,"Oxide.PlayerInteraction$$RpcMountSeat",&[wire::Value::U(id.into())]).is_ok());assert!(w.rpc(1,"Oxide.PlayerManager$$RpcExitVehicle",&[wire::Value::Floats(vec![0.;3]),wire::Value::Floats(vec![0.;3])]).is_ok());let save=g.special.snapshot(&g.world,1.);let mut h=game();h.special.restore(&mut h.world,&h.catalog,&save).unwrap();assert!(h.special.boxes.keys().any(|&id|h.special.parked(id)));}
#[test]fn seat_and_legacy_packets(){fn msg(c:u8,h:u16,p:&[u8])->Vec<u8>{let mut b=wire::varuint(1);b.push(c);b.extend(h.to_le_bytes());b.extend(wire::blob(Some(p)).unwrap());wire::message("Mirror.CommandMessage",&b)}for h in [19256,56962]{assert_eq!(session::command(&msg(4,h,&[]),1).unwrap().action,Action::ExitSeat);}let mut p=wire::varint(0);for _ in 0..7{p.extend(0f32.to_le_bytes());}p.extend(wire::varint(0));assert_eq!(session::command(&msg(12,48565,&p),1).unwrap().action,Action::IgnoredClientFx);}
#[test]fn dev_respawn_preserves_live_inventory(){let g=game();let mut p=g.spawn_local(1,0,0.).unwrap();p.hunger=43.;p.thirst=56.;p.health=32.;let old=p.slots.clone();let pos=p.position;assert!(g.respawn_local(&mut p,2,pos,1.).is_err());g.dev_respawn_local(&mut p,2,pos,1.).unwrap();assert_eq!(p.slots,old);assert_eq!((p.id,p.health,p.hunger,p.thirst),(2,100.,43.,56.));}
#[test]fn dev_place_and_upgrade(){let mut g=game();let mut p=g.spawn_local(1,0,0.).unwrap();let slots=p.slots.clone();let id=g.dev_place(&mut p,"A","foundation_wood").unwrap();assert_eq!(p.slots,slots);assert!(g.dev_place(&mut p,"A","foundation_wood").is_err());assert!(g.dev_upgrade(p.position,Some(id+1)).is_err());g.dev_upgrade(p.position,Some(id)).unwrap();assert_eq!(g.world.get(id).unwrap().grade,1);g.dev_upgrade(p.position,Some(id)).unwrap();assert_eq!(g.world.get(id).unwrap().grade,2);assert!(g.dev_upgrade(p.position,Some(id)).is_err());assert!(g.dev_place(&mut p,"A","workbench").is_err());p.slots.insert(1,g.catalog.item("workbench",1,-1).unwrap());let n=g.dev_place(&mut p,"A","workbench").unwrap();assert!(!p.slots.contains_key(&1));assert!(g.special.boxes.contains_key(&n));}
#[test]fn diagnostic_player_list_component(){let w=NetworkWire::open(&root().join("01_SURVIVAL_1X_7778")).unwrap();let rows=vec![("A".into(),"Player".into())];assert_eq!(w.player_list(&rows).unwrap(),w.player_list_component(&rows,2).unwrap());assert_ne!(w.player_list_component(&rows,3).unwrap(),w.player_list(&rows).unwrap());}

#[test]fn login_recovery_preserves_inventory_and_progress(){let g=game();let mut p=g.spawn_local(1,0,0.).unwrap();p.health=0.;p.coins=19;p.learned.insert("plank".into());let old=p.slots.clone();let record=p.snapshot(0.).unwrap();let mut q=g.restore_local(2,1,10.,&record).unwrap();assert_eq!(q.health,0.);g.prepare_login(&mut q,1,10.).unwrap();assert_eq!(q.health,100.);assert_eq!(q.slots,old);assert_eq!(q.coins,19);assert!(q.learned.contains("plank"));q.health=42.;g.prepare_login(&mut q,1,11.).unwrap();assert_eq!(q.health,42.);}

#[test]
fn vehicle_target_rpc_never_in_observer_batch(){
 let g=game();let p=g.spawn_local(35,0,0.).unwrap();let w=NetworkWire::open(&root().join("01_SURVIVAL_1X_7778")).unwrap();
 let parse=|raw:&[u8]| {let mut r=wire::Reader::new(raw);let mid=u16::from_le_bytes(r.array::<2>().unwrap());if mid!=wire::message_id("Mirror.RpcMessage"){return None;}let net=r.uint().unwrap();let comp=r.array::<1>().unwrap()[0];let hash=u16::from_le_bytes(r.array::<2>().unwrap());Some((net,comp,hash))};
 let enter=w.seat_transition(&p,15027,true).unwrap();let exit=w.seat_transition(&p,15027,false).unwrap();
 let hs:Vec<_>=enter.owner.iter().filter_map(|r|parse(r)).map(|(_,_,h)|h).collect();assert_eq!(hs,vec![11672,41144]);
 assert!(exit.owner.iter().filter_map(|r|parse(r)).any(|v|v==(35,4,57257)));
 for (transition,vehicle) in [(enter,Some(15027)),(exit,None)] {assert_eq!(transition.observer,vec![w.seat_state(35,vehicle).unwrap()]);assert!(transition.observer.iter().all(|r|parse(r).is_none()));}
}
