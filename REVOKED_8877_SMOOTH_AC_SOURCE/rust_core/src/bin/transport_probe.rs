//! Loopback-only network diagnostic. Not an authenticated game server.
use revoked_core::{transport, wire};
use std::{io, net::{TcpListener, TcpStream}, sync::{Arc, atomic::{AtomicUsize, Ordering}}, thread, time::{Duration, Instant}};
struct Permit(Arc<AtomicUsize>);
impl Drop for Permit {fn drop(&mut self){self.0.fetch_sub(1,Ordering::AcqRel);}}
fn session(mut stream: TcpStream, started: Instant) -> io::Result<()> {
    stream.set_nodelay(true)?;
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    while let Some(data)=transport::read_frame(&mut stream)? {
        let (_, messages)=wire::unbatch(&data).map_err(|_|io::Error::new(io::ErrorKind::InvalidData,"bad batch"))?;
        for raw in messages {
            let now=started.elapsed().as_secs_f64();
            match transport::control(raw,now).map_err(|_|io::Error::new(io::ErrorKind::InvalidData,"bad control message"))? {
                transport::Control::Pong(p)=>transport::write_messages(&mut stream,&[&p],now)?,
                transport::Control::Snapshot=>{},
                transport::Control::Other=>return Err(io::Error::new(io::ErrorKind::PermissionDenied,"probe does not support gameplay or login")),
            }
        }
    }
    Ok(())
}
fn main()->io::Result<()> {
    let listener=TcpListener::bind(("127.0.0.1",17778))?;
    let started=Instant::now(); let active=Arc::new(AtomicUsize::new(0));
    eprintln!("Transport probe on 127.0.0.1:17778; no game authentication, login refused");
    for incoming in listener.incoming(){
        let stream=incoming?;
        if active.fetch_add(1,Ordering::AcqRel)>=8 {active.fetch_sub(1,Ordering::AcqRel);continue;}
        let permit=Permit(active.clone());
        // A failed thread spawn drops the closure/permit, preserving the limit.
        thread::Builder::new().name("probe-client".into()).spawn(move||{let _permit=permit;let _=session(stream,started);})?;
    }
    Ok(())
}
