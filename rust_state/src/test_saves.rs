//! Isolated test-runtime persistence. Deliberately incompatible with production
//! players.json. The runtime is the sole writer; I/O occurs outside its mutex.
use crate::{gameplay::Player,store::{self,Record}};
use serde_json::{json,Value};
use std::{io,path::Path,sync::Arc};
const FORMAT: &str = "revoked-rust-test-players-v1";
fn invalid() -> io::Error { io::Error::new(io::ErrorKind::InvalidData,"invalid isolated player save") }
fn account_key(id:&str)->io::Result<String>{
    if id.is_empty() || id.len()>64 || !id.bytes().all(|b|b.is_ascii_hexdigit()) {return Err(invalid());}
    Ok(store::key(&id.to_ascii_uppercase()))
}
#[derive(Default)]
pub struct TestSaves { records:Arc<Record>, extra:Option<Arc<Value>>, revision:u64, written:u64 }
impl TestSaves {
    pub fn open(path:&Path)->io::Result<Self>{
        match std::fs::symlink_metadata(path){
            Ok(meta) if !meta.file_type().is_file()=>return Err(invalid()),
            Ok(_)=>{},
            Err(e) if e.kind()==io::ErrorKind::NotFound=>return Ok(Self::default()),
            Err(e)=>return Err(e),
        }
        let mut raw=store::read_object(path)?;
        if raw.get("format").and_then(Value::as_str)!=Some(FORMAT){return Err(invalid());}
        let records=match raw.remove("players"){Some(Value::Object(v))=>v,_=>return Err(invalid())};
        if records.iter().any(|(k,v)|k.len()!=64||!k.bytes().all(|b|b.is_ascii_hexdigit())||!v.is_object()){return Err(invalid());}
        let extra=raw.remove("world_extra").filter(|v|!v.is_null()).map(Arc::new);Ok(Self{records:Arc::new(records),extra,..Self::default()})
    }
    pub fn get(&self,account:&str)->io::Result<Option<&Record>>{
        Ok(self.records.get(&account_key(account)?).and_then(Value::as_object))
    }
    pub fn capture(&mut self,account:&str,player:&Player,now:f64)->io::Result<()> {
        let key=account_key(account)?;
        let record=Value::Object(player.snapshot(now).map_err(|_|invalid())?);
        if self.records.get(&key)==Some(&record){return Ok(());}
        let revision=self.revision.checked_add(1).ok_or_else(invalid)?;
        Arc::make_mut(&mut self.records).insert(key,record);self.revision=revision;Ok(())
    }
    /// Only the single save/tick writer consumes this snapshot. New updates
    /// while disk I/O is in progress remain dirty after acknowledgement.
    pub fn extra(&self)->Option<&Value>{self.extra.as_deref()}
    pub fn capture_extra(&mut self,value:Value)->io::Result<()> {if self.extra.as_deref()!=Some(&value){self.revision=self.revision.checked_add(1).ok_or_else(invalid)?;self.extra=Some(Arc::new(value));}Ok(())}
    pub fn pending(&self)->Option<(u64,Record)>{
        if self.revision==self.written{return None;}
        Some((self.revision,json!({"format":FORMAT,"players":self.records.as_ref(),"world_extra":self.extra.as_deref()}).as_object().unwrap().clone()))
    }
    /// Cheap immutable snapshot hand-off; serialization runs on the saver thread.
    pub fn pending_shared(&self)->Option<(u64,SaveSnapshot)>{(self.revision!=self.written).then(||(self.revision,SaveSnapshot{records:self.records.clone(),extra:self.extra.clone()}))}
    pub fn acknowledge(&mut self,revision:u64){
        if revision>self.written&&revision<=self.revision{self.written=revision;}
    }
}

pub struct SaveSnapshot{records:Arc<Record>,extra:Option<Arc<Value>>}
impl serde::Serialize for SaveSnapshot{
 fn serialize<S:serde::Serializer>(&self,serializer:S)->Result<S::Ok,S::Error>{use serde::ser::SerializeStruct;let mut s=serializer.serialize_struct("SaveSnapshot",3)?;s.serialize_field("format",FORMAT)?;s.serialize_field("players",self.records.as_ref())?;s.serialize_field("world_extra",&self.extra.as_deref())?;s.end()}
}
#[cfg(test)]mod shared_tests{use super::*;#[test]fn shared_snapshot_keeps_revision_and_format(){let mut saves=TestSaves::default();saves.capture_extra(json!({"version":1})).unwrap();let (rev,snap)=saves.pending_shared().unwrap();let (_,expected)=saves.pending().unwrap();assert_eq!(serde_json::to_value(&snap).unwrap(),Value::Object(expected));saves.capture_extra(json!({"version":2})).unwrap();assert_eq!(serde_json::to_value(snap).unwrap()["world_extra"]["version"],1);saves.acknowledge(rev);assert!(saves.pending_shared().is_some());}}
