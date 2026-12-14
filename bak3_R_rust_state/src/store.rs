//! Offline-compatible JSON storage. Only use a single writer, never alongside the live Python process.
use serde_json::{Map,Value};
use sha2::{Digest,Sha256};
use std::{fs::File,io::{self,BufReader,BufWriter,Write},path::Path};
pub type Record=Map<String,Value>;
pub fn key(account:&str)->String{format!("{:x}",Sha256::digest(account.as_bytes()))}
fn invalid(msg:&str)->io::Error{io::Error::new(io::ErrorKind::InvalidData,msg)}
pub fn read_object(path:&Path)->io::Result<Record>{
    let v:Value=serde_json::from_reader(BufReader::new(File::open(path)?)).map_err(io::Error::other)?;
    v.as_object().cloned().ok_or_else(||invalid("expected JSON object"))
}
pub fn atomic_write(path:&Path,value:&Record)->io::Result<()> {atomic_write_serializable(path,value)}
pub fn atomic_write_serializable(path:&Path,value:&impl serde::Serialize)->io::Result<()> {
    let dir=path.parent().filter(|x|!x.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let mut tmp=tempfile::NamedTempFile::new_in(dir)?;
    {let mut w=BufWriter::new(tmp.as_file_mut());serde_json::to_writer(&mut w,value).map_err(io::Error::other)?;w.write_all(b"\n")?;w.flush()?;}
    tmp.as_file().sync_all()?;
    tmp.persist(path).map_err(|e|e.error)?;
    #[cfg(unix)] File::open(dir)?.sync_all()?;
    Ok(())
}
pub struct PlayerStore{records:Record}
impl PlayerStore {
    pub fn open(path:&Path)->io::Result<Self>{let records=read_object(path)?;if records.values().any(|v|!v.is_object()){return Err(invalid("invalid player record"));}Ok(Self{records})}
    pub fn len(&self)->usize{self.records.len()}
    pub fn get(&self,account:&str)->Option<&Record>{self.records.get(&key(account)).or_else(||self.records.get(account))?.as_object()}
    /// Update gameplay fields only; preserve tags, roles, unknown fields, and unrelated records.
    pub fn save_gameplay(&mut self,account:&str,patch:&Record)->io::Result<()> {
        if account.is_empty() {return Err(invalid("empty account"));}
        const FIELDS:&[&str]=&["slots","position","selected","blueprints","coins","skin_entitlements","queue"];
        if patch.keys().any(|k|!FIELDS.contains(&k.as_str())){return Err(invalid("unexpected gameplay field"));}
        let mut rec=self.get(account).cloned().unwrap_or_default();
        for(k,v)in patch{rec.insert(k.clone(),v.clone());}
        self.records.insert(key(account),Value::Object(rec));Ok(())
    }
    pub fn flush(&self,path:&Path)->io::Result<()>{atomic_write(path,&self.records)}
}
#[cfg(test)] mod tests{
    use super::*;
    #[test]fn preserve_data(){let d=tempfile::tempdir().unwrap();let p=d.path().join("players.json");std::fs::write(&p,r#"{"ABC":{"tag":"Admin","custom":1,"coins":8},"OTHER":{"coins":2}}"#).unwrap();let mut s=PlayerStore::open(&p).unwrap();let patch=serde_json::json!({"coins":20});s.save_gameplay("ABC",patch.as_object().unwrap()).unwrap();s.flush(&p).unwrap();let t=PlayerStore::open(&p).unwrap();assert_eq!(t.get("ABC").unwrap()["tag"],"Admin");assert_eq!(t.get("ABC").unwrap()["coins"],20);assert_eq!(t.get("OTHER").unwrap()["coins"],2);assert_eq!(t.get("ABC").unwrap()["custom"],1);}
    #[test]fn corrupt_is_not_empty(){let d=tempfile::tempdir().unwrap();let p=d.path().join("players.json");std::fs::write(&p,"{").unwrap();assert!(PlayerStore::open(&p).is_err());}
}
