use revoked_state::{gameplay::Game,network_wire::{self,NetworkWire},session::Move,inventory};
use revoked_core::{wire,crafting::Slots};
use std::path::Path;
fn root()->std::path::PathBuf{Path::new(env!("CARGO_MANIFEST_DIR")).join("..")}
fn fixture(name:&str,actual:Vec<u8>){let hex=actual.iter().map(|b|format!("{b:02x}")).collect::<Vec<_>>().join("");let expected=include_str!("fixtures/network_stage6.tsv").lines().find_map(|l|{let(k,v)=l.split_once('\t')?;(k==name).then_some(v)}).unwrap();assert_eq!(hex,expected,"{name}");}
#[test]fn original_wire(){let r=root();let g=Game::open(&r).unwrap();let w=NetworkWire::open(&r.join("01_SURVIVAL_1X_7778")).unwrap();fixture("scene",network_wire::scene_object().unwrap());fixture("empty_slot",w.slot(1,&Slots::new(),3).unwrap());fixture("chat",w.rpc(1,"Oxide.PlayerManager$$RpcSay",&[wire::Value::String(Some("Test".into())),wire::Value::String(Some("Test: hello".into()))]).unwrap());fixture("move",w.moved(1,&Move{state:2,position:[1.,2.,3.],direction:[4.,5.,6.],velocity:[7.,8.,9.],yaw:10.}).unwrap());fixture("destroy",network_wire::remove(10000,true));fixture("craft_clear",network_wire::craft_change(1,4,0,None).unwrap());fixture("tree",w.entity(g.world.get(10000).unwrap()).unwrap());}
#[test]
fn all_resources_encode() {
    let root = root();
    let game = Game::open(&root).unwrap();
    let network = NetworkWire::open(&root.join("01_SURVIVAL_1X_7778")).unwrap();
    assert_eq!(game.world.len(), 4168);
    for entity in game.world.iter() {
        let bytes = network.entity(entity).unwrap();
        assert_eq!(&bytes[..2], &wire::message_id("Mirror.SpawnMessage").to_le_bytes());
    }
    let player = game.spawn_local(1, 0, 0.).unwrap();
    // Initial player state, all 34 inventory slots, then equipment, health and protection.
    assert_eq!(network.initialize(&player).unwrap().len(), 7 + 34 + 3);
}
#[test]fn personal_inventory_no_dup(){let g=Game::open(&root()).unwrap();let mut s=Slots::new();s.insert(24,g.catalog.item("log",10,-1).unwrap());inventory::split(&mut s,24,3).unwrap();assert_eq!(s[&0].amount,3);assert_eq!(s[&24].amount,7);inventory::drag(&mut s,&g.catalog,0,24).unwrap();assert_eq!(s.values().map(|v|v.amount).sum::<u32>(),10);assert!(inventory::drag(&mut s,&g.catalog,24,30).is_err());assert!(inventory::split(&mut s,24,10).is_err());}
