//! PlayFab API adapter. Blocking HTTP: run only in a bounded background pool.
//! No client-supplied account is accepted in lieu of a verified session ticket.
use reqwest::blocking::Client;
use serde_json::{json,Value};
use std::time::Duration;
#[derive(Debug,PartialEq,Eq)]pub enum Error{Configuration,InvalidTicket,Unavailable,InvalidResponse}
#[derive(Debug,Clone,PartialEq,Eq)]pub struct VerifiedAccount { id:String, name:String }
impl VerifiedAccount{pub fn id(&self)->&str{&self.id} pub fn name(&self)->&str{&self.name} pub fn set_local_name(&mut self,s:&str){let n=clean_name(s);if !n.is_empty(){self.name=n;}}}
#[derive(Debug,Clone,PartialEq,Eq)]pub struct LiveConfig{pub name:String,pub capacity:usize,pub revision:u64}
pub fn parse_live_config(v:&Value,port:u16)->Result<LiveConfig,Error>{
 let d=&v["data"];if d.get("Error").is_some_and(|e|!e.is_null()){return Err(Error::InvalidResponse);}
 let f=&d["FunctionResult"];let name=f["name"].as_str().filter(|n|!n.trim().is_empty()&&n.len()<=128&&!n.chars().any(|c|c.is_control())).ok_or(Error::InvalidResponse)?;
 let capacity=f["capacity"].as_u64().filter(|n|(1..=512).contains(n)).ok_or(Error::InvalidResponse)? as usize;
 if f["id"]!="rust_recovery_1x"||f["port"].as_u64()!=Some(port as u64){return Err(Error::InvalidResponse);}
 Ok(LiveConfig{name:name.into(),capacity,revision:d["Revision"].as_u64().filter(|n|*n>0).ok_or(Error::InvalidResponse)?})
}
pub struct PlayFab{client:Client,title:String,secret:String}
impl PlayFab{
    pub fn new(title:&str,secret:&str)->Result<Self,Error>{if title.is_empty()||title.len()>32||!title.bytes().all(|b|b.is_ascii_hexdigit())||secret.trim().is_empty(){return Err(Error::Configuration);}
        let client=Client::builder().timeout(Duration::from_secs(6)).redirect(reqwest::redirect::Policy::none()).build().map_err(|_|Error::Configuration)?;Ok(Self{client,title:title.into(),secret:secret.into()})}
    fn call(&self,path:&str,body:&Value,auth:bool)->Result<Value,Error>{
        let response=self.client.post(format!("https://{}.playfabapi.com/{}",self.title,path)).header("X-SecretKey",self.secret.as_str()).json(body).send().map_err(|_|Error::Unavailable)?;
        let status=response.status().as_u16();if auth&&matches!(status,400|401|403){return Err(Error::InvalidTicket);}if status!=200{return Err(Error::Unavailable);}
        let v:Value=response.json().map_err(|_|Error::InvalidResponse)?;if v.get("code").and_then(Value::as_u64)!=Some(200){return Err(Error::InvalidResponse);}Ok(v)
    }
    pub fn live_config(&self,account:&str,port:u16)->Result<LiveConfig,Error>{
        let body=json!({"PlayFabId":account,"FunctionName":"GetRecoveryServerConfig","RevisionSelection":"Live","GeneratePlayStreamEvent":false});
        let response=self.client.post(format!("https://{}.playfabapi.com/Server/ExecuteCloudScript",self.title)).header("X-SecretKey",self.secret.as_str()).json(&body).send().map_err(|e|{eprintln!("PlayFab config HTTP failed: timeout={} connect={}",e.is_timeout(),e.is_connect());Error::Unavailable})?;
        let status=response.status().as_u16();let v:Value=response.json().map_err(|_|{eprintln!("PlayFab config: HTTP {status}, non-JSON response");Error::InvalidResponse})?;
        if status!=200||v["code"].as_u64()!=Some(200){eprintln!("PlayFab config: HTTP {status}, errorCode={:?}",v["errorCode"].as_u64());return Err(Error::Unavailable);}
        if v["data"].get("Error").is_some_and(|e|!e.is_null()){let code=v["data"]["Error"]["Error"].as_str().filter(|s|s.len()<=80&&s.bytes().all(|b|b.is_ascii_alphanumeric()||b==b'_'));eprintln!("PlayFab config CloudScript error: {:?}, revision={:?}",code,v["data"]["Revision"].as_u64());}
        parse_live_config(&v,port).map_err(|e|{eprintln!("PlayFab config invalid: revision={:?}, returned_port={:?}, capacity={:?}, expected_port={port}",v["data"]["Revision"].as_u64(),v["data"]["FunctionResult"]["port"].as_u64(),v["data"]["FunctionResult"]["capacity"].as_u64());e})
    }
    pub fn authenticate(&self,ticket:&str)->Result<VerifiedAccount,Error>{if ticket.trim().is_empty()||ticket.len()>8192{return Err(Error::InvalidTicket);}let response=self.call("Server/AuthenticateSessionTicket",&json!({"SessionTicket":ticket}),true)?;let mut a=parse_identity(&response)?;
        if display_name(&response["data"]["UserInfo"]).is_none(){
            // Same authenticated Client/GetAccountInfo lookup as SOLO, outside gameplay lock.
            if let Ok(r)=self.client.post(format!("https://{}.playfabapi.com/Client/GetAccountInfo",self.title)).header("X-Authorization",ticket).json(&json!({})).send(){
                if let Ok(v)=r.error_for_status().and_then(|r|r.json::<Value>()){let info=&v["data"]["AccountInfo"];if v["code"].as_u64()==Some(200)&&info["PlayFabId"].as_str().is_some_and(|id|id.eq_ignore_ascii_case(a.id())){if let Some(n)=display_name(info){a.name=n;}}}
            }
        }Ok(a)}
    /// Separate test heartbeat: never overwrite the live Python server's key.
    pub fn report_test(&self,name:&str,players:u32,capacity:u32,now:u64,online:bool)->Result<(),Error>{
        let stats=test_stats(name,players,capacity,now,online)?;
        self.call("Admin/SetTitleData",&json!({"Key":"server_stats_rust_test_1x","Value":stats.to_string()}),false)?;Ok(())
    }
    pub fn report(&self,name:&str,players:u32,capacity:u32,now:u64)->Result<(),Error>{if name.is_empty()||capacity==0||players>capacity{return Err(Error::Configuration);}let stats=json!({"name":name,"server_id":"survival_1x","port":7778,"players":players,"capacity":capacity,"ping":-1,"ping_available":false,"updated_at":now});self.call("Admin/SetTitleData",&json!({"Key":"server_stats_survival_1x","Value":stats.to_string()}),false)?;Ok(())}
    /// Call only after the verified account has entered the world successfully.
    pub fn last_played(&self,account:&VerifiedAccount,now:u64)->Result<(),Error>{self.call("Server/UpdateUserReadOnlyData",&json!({"PlayFabId":account.id(),"Data":{"revoked_last_survival_1x":now.to_string()},"Permission":"Private"}),false)?;Ok(())}
    pub fn test_last_played(&self,account:&VerifiedAccount,now:u64)->Result<(),Error>{self.call("Server/UpdateUserReadOnlyData",&json!({"PlayFabId":account.id(),"Data":{"revoked_last_rust_recovery_1x":now.to_string()},"Permission":"Private"}),false)?;Ok(())}
    pub fn recovery_stats(&self,name:&str,port:u16,players:u32,capacity:u32,now:u64,online:bool)->Result<(),Error>{if name.trim().is_empty()||port==0||capacity==0||capacity>512||players>512{return Err(Error::Configuration);}let stats=json!({"name":name,"server_id":"rust_recovery_1x","port":port,"players":players,"capacity":capacity,"updated_at":now,"online":online,"ping":-1,"ping_available":false});self.call("Admin/SetTitleData",&json!({"Key":"server_stats_rust_recovery_1x","Value":stats.to_string()}),false)?;Ok(())}
    pub fn test_presence(&self,accounts:&[String],now:u64)->Result<(),Error>{let value=json!({"updated_at":now,"accounts":accounts});self.call("Server/SetTitleInternalData",&json!({"Key":"revoked_presence_rust_recovery_1x","Value":value.to_string()}),false)?;Ok(())}

}
fn display_name(info:&Value)->Option<String>{[info.pointer("/TitleInfo/DisplayName"),info.get("Username")].into_iter().flatten().filter_map(Value::as_str).map(clean_name).find(|n|!n.is_empty())}
pub fn clean_name(s:&str)->String{s.trim().chars().filter(|c|!c.is_control()).map(|c|match c{'<'=>'‹','>'=>'›',c=>c}).take(24).collect()}
pub fn test_stats(name:&str,players:u32,capacity:u32,now:u64,online:bool)->Result<Value,Error>{if name.trim().is_empty()||name.len()>128||capacity==0||players>capacity{return Err(Error::Configuration);}Ok(json!({"name":name,"server_id":"rust_test_1x","port":7798,"players":players,"capacity":capacity,"updated_at":now,"online":online,"ping":-1,"ping_available":false}))}
fn parse_identity(v:&Value)->Result<VerifiedAccount,Error>{let d=v.get("data").ok_or(Error::InvalidResponse)?;if d.get("IsSessionTicketExpired").and_then(Value::as_bool)==Some(true){return Err(Error::InvalidTicket);}let id=d.get("UserInfo").and_then(|x|x.get("PlayFabId")).and_then(Value::as_str).ok_or(Error::InvalidTicket)?;if id.is_empty()||id.len()>64||!id.bytes().all(|b|b.is_ascii_hexdigit()){return Err(Error::InvalidResponse);}let info=&d["UserInfo"];
 let name=display_name(info).unwrap_or_else(||format!("Player {}",&id[id.len().saturating_sub(4)..]));
 Ok(VerifiedAccount{id:id.into(),name})}
#[cfg(test)]mod tests{use super::*;#[test]fn verified_identity(){assert_eq!(parse_identity(&json!({"data":{"IsSessionTicketExpired":false,"UserInfo":{"PlayFabId":"ABC123"}}})).unwrap().id(),"ABC123");assert_eq!(parse_identity(&json!({"data":{"IsSessionTicketExpired":true,"UserInfo":{"PlayFabId":"ABC123"}}})),Err(Error::InvalidTicket));assert!(parse_identity(&json!({"data":{}})).is_err());}}

#[cfg(test)]mod stage12_tests{use super::*;#[test]fn nickname_and_isolated_stats(){let a=parse_identity(&json!({"data":{"UserInfo":{"PlayFabId":"ABC123","TitleInfo":{"DisplayName":"<Тест>"}}}})).unwrap();assert_eq!(a.id(),"ABC123");assert_eq!(a.name(),"‹Тест›");let b=parse_identity(&json!({"data":{"UserInfo":{"PlayFabId":"ABC123"}}})).unwrap();assert_eq!(b.name(),"Player C123");let s=test_stats("RUST",2,8,100,true).unwrap();assert_eq!(s["server_id"],"rust_test_1x");assert_eq!(s["port"],7798);assert_eq!(s["ping"],-1);assert!(test_stats("RUST",9,8,100,true).is_err());}}

#[cfg(test)]mod social_history_tests{use super::*;use crate::social::History;#[test]fn bounded_history(){let a=parse_identity(&json!({"data":{"UserInfo":{"PlayFabId":"ABC123"}}})).unwrap();let mut h=History::default();assert!(h.enqueue(&a,0.));assert!(!h.enqueue(&a,1.));assert_eq!(h.pop().unwrap().id(),a.id());assert!(!h.enqueue(&a,2.));h.mark(&a,2.);assert!(!h.enqueue(&a,61.));assert!(h.enqueue(&a,62.));assert!(h.pop().is_some());h.failed();assert!(h.enqueue(&a,63.));}}

#[cfg(test)]mod retry_tests{use super::*;use crate::social::History;#[test]fn bounded_retry(){let a=parse_identity(&json!({"data":{"UserInfo":{"PlayFabId":"A123"}}})).unwrap();let mut h=History::default();assert!(h.enqueue(&a,0.));for n in 0..4{let t=n as f64*5.;assert!(h.pop_at(t).is_some());h.retry(&a,t);assert!(h.pop_at(t+1.).is_none());}assert!(h.pop_at(30.).is_none());assert!(h.enqueue(&a,31.));assert!(h.pop_at(31.).is_some());h.mark(&a,31.);assert!(!h.enqueue(&a,32.));}}

#[cfg(test)]mod live_config_tests{use super::*;#[test]fn validates_revision_and_capacity(){let mut v=json!({"data":{"Revision":9,"FunctionResult":{"id":"rust_recovery_1x","port":7796,"name":"[GLOBAL] SURVIVAL 10X","capacity":150}}});assert_eq!(parse_live_config(&v,7796).unwrap().capacity,150);assert!(parse_live_config(&v,7778).is_err());v["data"]["FunctionResult"]["capacity"]=json!(0);assert!(parse_live_config(&v,7796).is_err());}}

/// Cache only a previously validated configuration, scoped to the title and port.
pub fn load_live_cache(path:&std::path::Path,title:&str,port:u16)->Result<LiveConfig,Error>{
 let data=crate::store::read_object(path).map_err(|_|Error::Unavailable)?;
 if data.get("title").and_then(Value::as_str)!=Some(title){return Err(Error::InvalidResponse);}
 parse_live_config(&Value::Object(data),port)
}
pub fn save_live_cache(path:&std::path::Path,title:&str,port:u16,config:&LiveConfig)->std::io::Result<()> {
 let v=json!({"title":title,"data":{"Revision":config.revision,"FunctionResult":{"id":"rust_recovery_1x","port":port,"name":config.name,"capacity":config.capacity}}});
 parse_live_config(&v,port).map_err(|_|std::io::Error::other("invalid live config"))?;
 crate::store::atomic_write(path,v.as_object().unwrap())
}
#[cfg(test)]mod cache_tests{use super::*;#[test]fn live_cache_scoped_and_validated(){let d=tempfile::tempdir().unwrap();let p=d.path().join("cache.json");assert!(load_live_cache(&p,"ABC",7796).is_err());let c=LiveConfig{name:"Test name".into(),capacity:123,revision:9};save_live_cache(&p,"ABC",7796,&c).unwrap();assert_eq!(load_live_cache(&p,"ABC",7796).unwrap(),c);assert!(load_live_cache(&p,"DEF",7796).is_err());assert!(load_live_cache(&p,"ABC",7778).is_err());let mut invalid=c.clone();invalid.capacity=0;assert!(save_live_cache(&p,"ABC",7796,&invalid).is_err());assert_eq!(load_live_cache(&p,"ABC",7796).unwrap(),c);std::fs::write(&p,"broken").unwrap();assert!(load_live_cache(&p,"ABC",7796).is_err());}}
