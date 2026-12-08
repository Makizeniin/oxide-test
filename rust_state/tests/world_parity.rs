use revoked_state::world::World;
use std::{path::PathBuf,collections::BTreeMap};
use serde::Deserialize;
#[derive(Deserialize)]struct Case{position:[f64;3],ids:Vec<u32>}
#[test]fn actual_resource_map(){let p=PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../01_SURVIVAL_1X_7778/resource_world.json");let w=World::from_resources(&p).unwrap();assert_eq!(w.len(),2531);let mut counts=BTreeMap::new();for e in w.iter(){*counts.entry(e.kind.as_ref()).or_insert(0usize)+=1;}assert_eq!(counts.get("tree"),Some(&2202));assert_eq!(counts.get("barrel"),Some(&329));let cases:Vec<Case>=serde_json::from_str(include_str!("fixtures/resource_aoi.json")).unwrap();for c in cases{assert_eq!(w.visible(c.position).unwrap(),c.ids,"AOI at {:?}",c.position);}}
