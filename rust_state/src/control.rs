//! Private Unix socket. Explicit allowlisted game panel requests; never a shell.
use std::{fs,io::{self,Read,Write},os::unix::{fs::{FileTypeExt,PermissionsExt},net::{UnixListener,UnixStream}},path::{Path,PathBuf},sync::{Arc,atomic::{AtomicBool,Ordering}},thread,time::Duration};
use serde_json::{json,Value};
pub struct Server{stop:Arc<AtomicBool>,worker:Option<thread::JoinHandle<()>>,path:PathBuf}
impl Drop for Server{fn drop(&mut self){self.stop.store(true,Ordering::Relaxed);if let Some(w)=self.worker.take(){let _=w.join();}let _=fs::remove_file(&self.path);}}
fn request(mut s:UnixStream,status:&impl Fn()->io::Result<Value>,admin:&impl Fn(Value)->io::Result<Value>)->io::Result<()>{
 s.set_read_timeout(Some(Duration::from_millis(300)))?;s.set_write_timeout(Some(Duration::from_millis(300)))?;
 let mut b=Vec::new();for byte in (&mut s).bytes().take(4097){let byte=byte?;b.push(byte);if byte==b'\n'{break;}}
 let response=if b==b"status\n"{status().unwrap_or_else(|_|json!({"ok":false,"error":"busy or configuration invalid"}))}else if b.len()<=4096 && b.last()==Some(&b'\n') && b.first()==Some(&b'{'){ match serde_json::from_slice::<Value>(&b){Ok(v)=>admin(v).unwrap_or_else(|e|json!({"ok":false,"error":e.to_string()})),Err(_)=>json!({"ok":false,"error":"invalid request"})}}else{json!({"ok":false,"error":"unsupported"})};
 serde_json::to_writer(&mut s,&response).map_err(io::Error::other)?;s.write_all(b"\n")
}
pub fn start(path:&Path,status:impl Fn()->io::Result<Value>+Send+'static)->io::Result<Server>{start_with(path,status,|_|Ok(json!({"ok":false,"error":"unsupported"})))}
pub fn start_with(path:&Path,status:impl Fn()->io::Result<Value>+Send+'static,admin:impl Fn(Value)->io::Result<Value>+Send+'static)->io::Result<Server>{
 if let Ok(meta)=fs::symlink_metadata(path){if !meta.file_type().is_socket(){return Err(io::Error::other("control path exists and is not a socket"));}match UnixStream::connect(path){Ok(_)=>return Err(io::Error::other("control socket already in use")),Err(e) if e.kind()==io::ErrorKind::ConnectionRefused=>fs::remove_file(path)?,Err(e)=>return Err(e)}}
 let listener=UnixListener::bind(path)?;fs::set_permissions(path,fs::Permissions::from_mode(0o600))?;listener.set_nonblocking(true)?;
 let stop=Arc::new(AtomicBool::new(false));let flag=stop.clone();let worker=thread::spawn(move||while !flag.load(Ordering::Relaxed){match listener.accept(){Ok((s,_))=>{let _=request(s,&status,&admin);},Err(e) if e.kind()==io::ErrorKind::WouldBlock=>thread::sleep(Duration::from_millis(20)),Err(_)=>break}});
 Ok(Server{stop,worker:Some(worker),path:path.into()})
}
#[cfg(test)]mod tests{use super::*;#[test]fn local_status(){let d=tempfile::tempdir().unwrap();let path=d.path().join("ctrl.sock");let server=start(&path,||Ok(json!({"ok":true,"online":0}))).unwrap();assert_eq!(fs::metadata(&path).unwrap().permissions().mode()&0o777,0o600);for(q,ok)in [("status\n",true),("restart\n",false)]{let mut s=UnixStream::connect(&path).unwrap();s.write_all(q.as_bytes()).unwrap();let mut res=String::new();s.read_to_string(&mut res).unwrap();assert_eq!(serde_json::from_str::<Value>(&res).unwrap()["ok"],ok);}drop(server);assert!(!path.exists());}}
#[cfg(test)] mod apk_bridge_tests {use super::*;#[test]fn explicit_json_bridge(){let d=tempfile::tempdir().unwrap();let path=d.path().join("ctrl.sock");let _server=start_with(&path,||Ok(json!({"ok":true})),|v|Ok(json!({"ok":v["op"]=="players","received":v}))).unwrap();let mut s=UnixStream::connect(&path).unwrap();s.write_all(b"{\"op\":\"players\",\"account\":\"ABC\"}\n").unwrap();let mut res=String::new();s.read_to_string(&mut res).unwrap();let v:Value=serde_json::from_str(&res).unwrap();assert_eq!(v["ok"],true);assert_eq!(v["received"]["account"],"ABC");}}
