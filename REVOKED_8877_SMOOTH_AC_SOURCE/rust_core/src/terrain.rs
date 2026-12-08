//! Bilinear height interpolation using original SOLO coordinates and LE samples.
use std::path::Path;
pub struct Terrain { bytes: Vec<u8>, resolution: usize }
impl Terrain {
    pub fn from_bytes(bytes:Vec<u8>, resolution:usize)->Option<Self>{ if resolution<2 || resolution.checked_mul(resolution)?.checked_mul(2)? != bytes.len(){return None;} Some(Self{bytes,resolution}) }
    pub fn open(path:&Path,resolution:usize)->std::io::Result<Self>{let b=std::fs::read(path)?;Self::from_bytes(b,resolution).ok_or_else(||std::io::Error::new(std::io::ErrorKind::InvalidData,"terrain dimensions"))}
    pub fn height(&self,x:f64,z:f64)->Option<f64>{height(&self.bytes,self.resolution,x,z)}
}
pub fn height(bytes:&[u8],res:usize,x:f64,z:f64)->Option<f64>{
    if res<2 || res.checked_mul(res)?.checked_mul(2)? != bytes.len() || !x.is_finite() || !z.is_finite(){return None;}
    let gx=((x+1536.)/1.5).max(0.).min(res as f64-1.001);let gz=((z+1536.)/1.5).max(0.).min(res as f64-1.001);
    let ix=gx as usize;let iz=gz as usize;let fx=gx-ix as f64;let fz=gz-iz as f64;
    let at=|i:usize|u16::from_le_bytes([bytes[i*2],bytes[i*2+1]]) as f64;
    let i=iz*res+ix;let top=at(i)*(1.-fx)+at(i+1)*fx;let bottom=at(i+res)*(1.-fx)+at(i+res+1)*fx;
    Some((top*(1.-fz)+bottom*fz)*(1000./32767.)-500.)
}
