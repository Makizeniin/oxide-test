//! Read-only local diagnostic of the resource registry and optional save.
use revoked_state::{world::World,world_save::WorldSave};
use std::{path::PathBuf,error::Error,collections::BTreeMap};
fn main()->Result<(),Box<dyn Error>>{
 let mut args=std::env::args_os().skip(1);let root=PathBuf::from(args.next().unwrap_or_else(||".".into()));let game=root.join("01_SURVIVAL_1X_7778");
 let w=World::from_resources(&game.join("resource_world.json"))?;let mut kinds=BTreeMap::new();for e in w.iter(){*kinds.entry(e.kind.as_ref()).or_insert(0usize)+=1;}
 println!("Resources: {} {kinds:?}",w.len());println!("Visible at origin: {}",w.visible([0.;3])?.len());
 if let Some(p)=args.next(){let(w,used)=WorldSave::open_with_backup(&PathBuf::from(p))?;println!("Save: {:?}; pieces: {}; backpacks: {}; recyclers: {}",used,w.pieces().len(),w.backpacks().len(),w.recyclers().len());}
 Ok(())
}
