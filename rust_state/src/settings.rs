//! Single-server control settings; no process execution or destructive operations.
use crate::store::{atomic_write,read_object,Record};
use serde_json::{json,Value};
use std::{io,path::Path,collections::BTreeSet};
fn invalid(s:&str)->io::Error{io::Error::new(io::ErrorKind::InvalidInput,s)}
fn tg_id(s:&str)->bool{(4..=20).contains(&s.len()) && !s.starts_with('0') && s.bytes().all(|b|b.is_ascii_digit())}
fn pf_id(s:&str)->bool{(8..=32).contains(&s.len()) && s.bytes().all(|b|b.is_ascii_hexdigit())}
fn ids(v:&Value)->io::Result<BTreeSet<String>>{v.as_array().ok_or_else(||invalid("expected list"))?.iter().map(|v|v.as_str().map(str::to_owned).ok_or_else(||invalid("invalid id"))).collect()}
#[derive(Clone,Debug)]pub struct Settings{data:Record}
impl Default for Settings{fn default()->Self{Self{data:json!({"access":"passes","workers":7,"delegates":[],"devs":[],"wipe":null}).as_object().unwrap().clone()}}}
impl Settings{
    pub fn open(path:&Path)->io::Result<Self>{let mut s=Self::default();match read_object(path){Ok(r)=>s.data.extend(r),Err(e) if e.kind()==io::ErrorKind::NotFound=>{},Err(e)=>return Err(e)};s.validate()?;Ok(s)}
    fn validate(&self)->io::Result<()>{if !matches!(self.data["access"].as_str(),Some("passes"|"public")) || !self.data["workers"].as_u64().is_some_and(|n|(1..=7).contains(&n)) || ids(&self.data["delegates"])?.iter().any(|v|!tg_id(v)) || ids(&self.data["devs"])?.iter().any(|v|!pf_id(v)){return Err(invalid("invalid solo settings"));}Ok(())}
    pub fn full(&self,actor:&str,owner:&str)->bool{tg_id(owner) && tg_id(actor) && (actor==owner || ids(&self.data["delegates"]).is_ok_and(|x|x.contains(actor)))}
    pub fn public(&self)->bool{self.data["access"]=="public"}
    pub fn workers(&self)->u64{self.data["workers"].as_u64().unwrap_or(1)}
    pub fn as_record(&self)->&Record{&self.data}
    pub fn apply(&mut self,actor:&str,owner:&str,cmd:&str,args:&[&str],now:f64)->io::Result<()> {
        if !self.full(actor,owner){return Err(io::Error::new(io::ErrorKind::PermissionDenied,"not authorized"));}
        match(cmd,args){
            ("access",[v]) if matches!(*v,"passes"|"public")=>{self.data.insert("access".into(),json!(v));},
            ("workers",[v])=>{let n=v.parse::<u64>().map_err(|_|invalid("workers"))?;if !(1..=7).contains(&n){return Err(invalid("workers"));}self.data.insert("workers".into(),json!(n));},
            ("controller"|"uncontroller",[id,"confirm"]) if actor==owner && tg_id(id) && *id!=owner=>{let mut list=ids(&self.data["delegates"])?;if cmd=="controller"{list.insert((*id).into());}else{list.remove(*id);}self.data.insert("delegates".into(),json!(list));},
            // Timestamp is Unix UTC; actual wipe execution requires game runtime integration.
            ("wipeat",[ts,"confirm"])=>{let at=ts.parse::<f64>().map_err(|_|invalid("timestamp"))?;if !at.is_finite()||!now.is_finite()||at<now+60.||matches!(self.data["wipe"].get("state").and_then(Value::as_str),Some("running"|"failed")){return Err(invalid("wipe timestamp/state"));}self.data.insert("wipe".into(),json!({"at":at,"state":"scheduled","actor":actor}));},
            ("wipecancel",[]) if self.data["wipe"].get("state").and_then(Value::as_str)!=Some("running")=>{self.data.insert("wipe".into(),Value::Null);},
            _=>return Err(invalid("unsupported or unauthorized command")),
        };Ok(())
    }
    pub fn flush(&self,path:&Path)->io::Result<()>{self.validate()?;atomic_write(path,&self.data)}
}
pub fn load_rate(path:&Path)->io::Result<f64>{match read_object(path){Ok(x)=>x.get("gather").and_then(Value::as_f64).filter(|&v|revoked_core::crafting::valid_rate(v)).ok_or_else(||invalid("rate")),Err(e) if e.kind()==io::ErrorKind::NotFound=>Ok(1.),Err(e)=>Err(e)}}
pub fn write_rate(path:&Path,settings:&Settings,actor:&str,owner:&str,rate:f64)->io::Result<()>{if !settings.full(actor,owner){return Err(io::Error::new(io::ErrorKind::PermissionDenied,"not authorized"));}if !revoked_core::crafting::valid_rate(rate){return Err(invalid("rate"));}atomic_write(path,json!({"gather":rate}).as_object().unwrap())}
#[cfg(test)]mod tests{use super::*;#[test]fn roles(){let mut s=Settings::default();assert!(s.apply("2222","1111","access",&["public"],0.).is_err());s.apply("1111","1111","controller",&["2222","confirm"],0.).unwrap();s.apply("2222","1111","access",&["public"],0.).unwrap();assert!(s.public());assert!(s.apply("2222","1111","controller",&["3333","confirm"],0.).is_err());}#[test]fn schedule(){let mut s=Settings::default();assert!(s.apply("1111","1111","wipeat",&["20","confirm"],0.).is_err());s.apply("1111","1111","wipeat",&["100","confirm"],0.).unwrap();assert_eq!(s.data["wipe"]["state"],"scheduled");s.apply("1111","1111","wipecancel",&[],0.).unwrap();assert!(s.data["wipe"].is_null());}}
