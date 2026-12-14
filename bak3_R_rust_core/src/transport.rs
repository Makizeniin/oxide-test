//! Telepathy transport used by SOLO. No authentication or gameplay dispatch.
use crate::wire;
use std::io::{self, Read, Write};

pub const MAX_INBOUND: usize = 16 * 1024;
pub const TARGET_OUTBOUND: usize = 12 * 1024;
fn invalid() -> io::Error { io::Error::new(io::ErrorKind::InvalidData, "invalid Telepathy frame or message") }

/// Read one complete frame. EOF between frames is clean; partial frames are errors.
pub fn read_frame(r: &mut impl Read) -> io::Result<Option<Vec<u8>>> {
    let mut header = [0u8; 4];
    loop {
        match r.read(&mut header[..1]) {
            Ok(0) => return Ok(None), Ok(_) => break,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    r.read_exact(&mut header[1..])?;
    let n = u32::from_be_bytes(header) as usize;
    if !(8..=MAX_INBOUND).contains(&n) { return Err(invalid()); }
    let mut data = vec![0; n]; r.read_exact(&mut data)?;
    wire::unbatch(&data).map_err(|_| invalid())?;
    Ok(Some(data))
}

/// Build frames in order, preserving batch boundaries and rejecting oversized messages.
pub fn frames(messages: &[&[u8]], now: f64) -> io::Result<Vec<Vec<u8>>> {
    if !now.is_finite() { return Err(invalid()); }
    let mut result = Vec::new(); let mut chunk = Vec::new(); let mut size = 8;
    for &m in messages {
        if m.is_empty() { continue; }
        if m.len() < 2 || m.len() > MAX_INBOUND { return Err(invalid()); }
        let needed = wire::varuint(m.len() as u64).len() + m.len();
        if 8 + needed > MAX_INBOUND { return Err(invalid()); }
        if !chunk.is_empty() && size + needed > TARGET_OUTBOUND {
            result.push(make_frame(&chunk, now)?); chunk.clear(); size = 8;
        }
        chunk.push(m); size += needed;
    }
    if !chunk.is_empty() { result.push(make_frame(&chunk, now)?); }
    Ok(result)
}
fn make_frame(chunk: &[&[u8]], now: f64) -> io::Result<Vec<u8>> {
    wire::frame(&wire::batch(chunk, now).map_err(|_| invalid())?).map_err(|_| invalid())
}
pub fn write_messages(w: &mut impl Write, messages: &[&[u8]], now: f64) -> io::Result<()> {
    for frame in frames(messages, now)? { w.write_all(&frame)?; }
    w.flush()
}

/// Implement only the pre-auth ping and time snapshot, exactly as sess_1.py.
/// All other messages must go through a future authenticated dispatcher.
#[derive(Debug, PartialEq)]
pub enum Control { Pong(Vec<u8>), Snapshot, Other }
pub fn control(raw: &[u8], now: f64) -> wire::Result<Control> {
    let mut r = wire::Reader::new(raw);
    let id = u16::from_le_bytes(r.array::<2>()?);
    if id == wire::message_id("Mirror.NetworkPingMessage") {
        let local = r.f64()?; let predicted = r.f64()?; r.done()?;
        let fields = [local, now-local, now-predicted];
        if !fields.iter().all(|f| f.is_finite()) { return Err(wire::Error::Invalid); }
        let payload: Vec<u8> = fields.iter().flat_map(|f| f.to_le_bytes()).collect();
        Ok(Control::Pong(wire::message("Mirror.NetworkPongMessage", &payload)))
    } else if id == wire::message_id("Mirror.TimeSnapshotMessage") {
        r.done()?; Ok(Control::Snapshot)
    } else { Ok(Control::Other) }
}
