//! Lossless version-1 world snapshot reader/writer. Offline copy only.
use crate::store::{self,Record};
use serde_json::Value;
use std::{io,path::{Path,PathBuf}};
fn invalid(s:impl Into<String>)->io::Error{io::Error::new(io::ErrorKind::InvalidData,s.into())}
#[derive(Debug)]pub struct WorldSave {raw:Record}
impl WorldSave {
    pub fn open(p:&Path)->io::Result<Self>{Self::validate(store::read_object(p)?)}
    pub fn open_with_backup(p:&Path)->io::Result<(Self,PathBuf)>{match Self::open(p){Ok(w)=>Ok((w,p.to_owned())),Err(primary)=>{let mut b=p.as_os_str().to_os_string();b.push(".bak");let b=PathBuf::from(b);Self::open(&b).map(|w|(w,b)).map_err(|secondary|invalid(format!("primary: {primary}; backup: {secondary}")))}}}
    pub fn validate(raw:Record)->io::Result<Self>{
        if raw.get("version").and_then(Value::as_u64)!=Some(1){return Err(invalid("unsupported world version"));}
        for name in ["pieces","backpacks","recyclers"] {
            let rows=raw.get(name).and_then(Value::as_array).ok_or_else(||invalid(format!("missing or invalid {name}")))?;
            for (i,row) in rows.iter().enumerate(){let err=||invalid(format!("invalid {name}[{i}]"));let obj=row.as_object().ok_or_else(err)?;
                let p=obj.get("pos").and_then(Value::as_array).ok_or_else(err)?;
                if p.len()!=3||!p.iter().all(|v|v.as_f64().is_some_and(|n|n.is_finite()&&n.abs()<=1e6)){return Err(err());}
                if name!="recyclers" && !obj.get("prefab").and_then(Value::as_str).is_some_and(|s|!s.is_empty()){return Err(err());}
                if name=="backpacks" && (!obj.get("born").and_then(Value::as_f64).is_some_and(|n|n.is_finite()&&n>=0.)||!obj.get("box").and_then(Value::as_object).and_then(|b|b.get("slots")).is_some_and(Value::is_object)){return Err(err());}
            }
        }Ok(Self{raw})
    }
    pub fn pieces(&self)->&[Value]{self.raw["pieces"].as_array().unwrap()}
    pub fn backpacks(&self)->&[Value]{self.raw["backpacks"].as_array().unwrap()}
    pub fn recyclers(&self)->&[Value]{self.raw["recyclers"].as_array().unwrap()}
    /// Refuse to overwrite any existing snapshot; never touch a live Python save.
    pub fn export_copy(&self,p:&Path)->io::Result<()> {use std::io::Write;let dir=p.parent().filter(|x|!x.as_os_str().is_empty()).unwrap_or(Path::new("."));let mut tmp=tempfile::NamedTempFile::new_in(dir)?;serde_json::to_writer(tmp.as_file_mut(),&self.raw).map_err(io::Error::other)?;tmp.as_file_mut().write_all(b"\n")?;tmp.as_file().sync_all()?;tmp.persist_noclobber(p).map_err(|e|e.error)?;#[cfg(unix)]std::fs::File::open(dir)?.sync_all()?;Ok(())}
}
#[cfg(test)]mod tests{use super::*;use serde_json::json;
#[test]fn preserves_backpack_and_unknown_fields(){let d=tempfile::tempdir().unwrap();let p=d.path().join("save.json");let v=json!({"version":1,"pieces":[{"prefab":"wall","pos":[1,2,3],"lock":{"custom":7}}],"backpacks":[{"prefab":"bag","pos":[4,5,6],"born":123,"owner_name":"Name","box":{"panel":"playerloot","slots":{"0":{"name":"log","amount":3}}}}],"recyclers":[],"future":true});let w=WorldSave::validate(v.as_object().unwrap().clone()).unwrap();w.export_copy(&p).unwrap();assert!(w.export_copy(&p).is_err());assert_eq!(serde_json::from_str::<Value>(&std::fs::read_to_string(&p).unwrap()).unwrap(),v);}
#[test]fn fallback_keeps_primary(){let d=tempfile::tempdir().unwrap();let p=d.path().join("w.json");std::fs::write(&p,"{").unwrap();std::fs::write(d.path().join("w.json.bak"),r#"{"version":1,"pieces":[],"backpacks":[],"recyclers":[]}"#).unwrap();let (_,used)=WorldSave::open_with_backup(&p).unwrap();assert_eq!(used,d.path().join("w.json.bak"));assert_eq!(std::fs::read_to_string(p).unwrap(),"{");}
}
