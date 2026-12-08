//! Read-only diagnostics; no game server is started.
use revoked_state::{inventory::Catalog,settings::{Settings,load_rate},store::PlayerStore};
use std::{path::PathBuf,error::Error};
fn main()->Result<(),Box<dyn Error>>{
    let root=PathBuf::from(std::env::args_os().nth(1).unwrap_or_else(||".".into()));
    let game=root.join("01_SURVIVAL_1X_7778");
    let cat=Catalog::load(&game.join("gameplay_manifest.json"))?;
    println!("Catalog: {} items",cat.items.len());
    let settings=Settings::open(&root.join("solo_settings.json"))?;
    println!("Rate: {}; workers: {}; public: {}",load_rate(&game.join("server_rates.json"))?,settings.workers(),settings.public());
    let path=game.join("players.json");
    if path.exists(){println!("Player records: {}",PlayerStore::open(&path)?.len());}else{println!("No player save supplied");}
    let terrain=revoked_core::terrain::Terrain::open(&root.join("00_SHARED_STATIC/terrain-4128ad82-8396802.bin"),2049)?;
    println!("Terrain: validated; height at origin: {:?}",terrain.height(0.,0.));
    Ok(())
}
