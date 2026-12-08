//! Port of the SOLO wire.py framing and primitive codec. No socket or auth layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error { Truncated, TooLong, Invalid, Trailing }
pub type Result<T> = std::result::Result<T, Error>;

pub fn varuint(v: u64) -> Vec<u8> {
    if v <= 240 { return vec![v as u8]; }
    if v <= 2287 { let n = v - 240; return vec![241 + (n >> 8) as u8, n as u8]; }
    if v <= 67823 { let n = (v - 2288) as u16; let b = n.to_be_bytes(); return vec![249,b[0],b[1]]; }
    let n = (((64 - v.leading_zeros()) as usize + 7) / 8).max(3);
    let mut out = vec![(247+n) as u8]; out.extend_from_slice(&v.to_le_bytes()[..n]); out
}
pub fn varint(v: i64) -> Vec<u8> { varuint(((v as u64) << 1) ^ ((v >> 63) as u64)) }
pub fn string(v: Option<&str>) -> Result<Vec<u8>> {
    let Some(v) = v else { return Ok(vec![0,0]); };
    if v.len() > 65534 { return Err(Error::TooLong); }
    let mut out = ((v.len()+1) as u16).to_le_bytes().to_vec(); out.extend_from_slice(v.as_bytes()); Ok(out)
}
pub fn blob(v: Option<&[u8]>) -> Result<Vec<u8>> {
    let Some(v) = v else { return Ok(vec![0]); };
    let n = u64::try_from(v.len()).map_err(|_| Error::TooLong)?.checked_add(1).ok_or(Error::TooLong)?;
    let mut out = varuint(n); out.extend_from_slice(v); Ok(out)
}
pub fn stable_hash(s: &str) -> u32 { s.chars().fold(2166136261u32, |h,c| (h ^ (c as u32 & 255)).wrapping_mul(16777619)) }
pub fn message_id(s: &str) -> u16 { let h = stable_hash(s); (h ^ (h >> 16)) as u16 }
pub fn message(s: &str, payload: &[u8]) -> Vec<u8> { let mut out = message_id(s).to_le_bytes().to_vec(); out.extend_from_slice(payload); out }
pub fn batch(messages: &[&[u8]], timestamp: f64) -> Result<Vec<u8>> {
    if !timestamp.is_finite() { return Err(Error::Invalid); }
    let mut out = timestamp.to_le_bytes().to_vec();
    for m in messages { if m.len() < 2 { return Err(Error::Invalid); } out.extend(varuint(m.len() as u64)); out.extend_from_slice(m); } Ok(out)
}
pub fn frame(data: &[u8]) -> Result<Vec<u8>> { let n = u32::try_from(data.len()).map_err(|_| Error::TooLong)?; let mut out = n.to_be_bytes().to_vec(); out.extend_from_slice(data); Ok(out) }

pub struct Reader<'a> { data: &'a [u8], pos: usize }
impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8]) -> Self { Self { data, pos: 0 } }
    pub fn remaining(&self) -> usize { self.data.len()-self.pos }
    pub fn take(&mut self, n: usize) -> Result<&'a [u8]> { if n > self.remaining() { return Err(Error::Truncated); } let p = self.pos; self.pos += n; Ok(&self.data[p..self.pos]) }
    pub fn array<const N: usize>(&mut self) -> Result<[u8;N]> { self.take(N)?.try_into().map_err(|_| Error::Truncated) }
    pub fn uint(&mut self) -> Result<u64> { let a = self.array::<1>()?[0]; Ok(match a {
        0..=240 => a as u64, 241..=248 => 240+256*(a as u64-241)+self.array::<1>()?[0] as u64,
        249 => 2288+u16::from_be_bytes(self.array::<2>()?) as u64,
        _ => { let mut b = [0;8]; let n = (a-247) as usize; b[..n].copy_from_slice(self.take(n)?); u64::from_le_bytes(b) }
    }) }
    pub fn integer(&mut self) -> Result<i64> { let v=self.uint()?; Ok(((v>>1) as i64)^-((v&1) as i64)) }
    pub fn string(&mut self) -> Result<Option<String>> { let n=u16::from_le_bytes(self.array::<2>()?) as usize; if n==0 {return Ok(None);} let mut raw=self.take(n-1)?; let mut s=String::new(); // Match Python errors='ignore', not replacement characters.
        while !raw.is_empty() { match std::str::from_utf8(raw) { Ok(v)=>{s.push_str(v);break;}, Err(e)=>{ let p=e.valid_up_to(); s.push_str(std::str::from_utf8(&raw[..p]).map_err(|_|Error::Invalid)?); match e.error_len(){Some(n)=>raw=&raw[p+n..],None=>break} } } } Ok(Some(s)) }
    pub fn blob(&mut self) -> Result<Option<&'a [u8]>> { let n=self.uint()?; if n==0 {return Ok(None);} Ok(Some(self.take(usize::try_from(n-1).map_err(|_|Error::TooLong)?)?)) }
    pub fn f32(&mut self) -> Result<f32> { let v=f32::from_le_bytes(self.array::<4>()?); if v.is_finite(){Ok(v)}else{Err(Error::Invalid)} }
    pub fn f64(&mut self) -> Result<f64> { let v=f64::from_le_bytes(self.array::<8>()?); if v.is_finite(){Ok(v)}else{Err(Error::Invalid)} }
    pub fn done(&self) -> Result<()> { if self.remaining()==0 {Ok(())}else{Err(Error::Trailing)} }
}
pub fn unbatch(data: &[u8]) -> Result<(f64, Vec<&[u8]>)> { let mut r=Reader::new(data); let t=r.f64()?; let mut m=Vec::new(); while r.remaining()>0 { let n=usize::try_from(r.uint()?).map_err(|_|Error::TooLong)?; if n<2{return Err(Error::Invalid);} m.push(r.take(n)?); } Ok((t,m)) }

#[derive(Debug, Clone, PartialEq)]
pub enum Value { U(u64), I(i64), Bool(bool), Float(f32), Double(f64), Floats(Vec<f32>), String(Option<String>), Strings(Option<Vec<Option<String>>>), Blob(Option<Vec<u8>>), Move { state:u8, fields:[f32;10] } }
fn range<T: TryFrom<u64>>(v:u64)->Result<T>{T::try_from(v).map_err(|_|Error::Invalid)}
fn signed<T: TryFrom<i64>>(v:i64)->Result<T>{T::try_from(v).map_err(|_|Error::Invalid)}
fn vector_len(kind:&str)->Option<usize>{match kind{"Vector2"=>Some(2),"Vector3"=>Some(3),"Vector4"|"Quaternion"=>Some(4),_=>None}}
pub fn encode(kind:&str, value:&Value)->Result<Vec<u8>> { use Value::*; Ok(match (kind,value) {
    ("Byte",U(v))=>vec![range::<u8>(*v)?], ("SByte",I(v))=>vec![signed::<i8>(*v)? as u8], ("Bool",Bool(v))=>vec![*v as u8],
    ("UShort",U(v))=>range::<u16>(*v)?.to_le_bytes().to_vec(),("Short",I(v))=>signed::<i16>(*v)?.to_le_bytes().to_vec(),
    ("UInt",U(v))=>range::<u32>(*v)?.to_le_bytes().to_vec(),("Int",I(v))=>signed::<i32>(*v)?.to_le_bytes().to_vec(),
    ("ULong",U(v))=>v.to_le_bytes().to_vec(),("Long",I(v))=>v.to_le_bytes().to_vec(),
    ("VarUInt"|"VarULong",U(v))=>varuint(*v),("VarInt"|"VarLong",I(v))=>varint(*v),
    ("Float",Float(v))=>v.to_le_bytes().to_vec(),("Double",Double(v))=>v.to_le_bytes().to_vec(),
    ("String",String(v))=>string(v.as_deref())?,("ArraySegmentAndSize"|"BytesAndSize",Blob(v))=>blob(v.as_deref())?,
    ("StringArray",Strings(v))=>{let Some(v)=v else{return Ok(vec![0]);};let mut b=varuint(v.len() as u64+1);for s in v{b.extend(string(s.as_deref())?);}b},
    ("Move",Move{state,fields})=>{let mut b=vec![*state];for f in fields{b.extend(f.to_le_bytes());}b},
    (k,Floats(v)) if vector_len(k)==Some(v.len())=>v.iter().flat_map(|f|f.to_le_bytes()).collect(),
    _=>return Err(Error::Invalid)
}) }
pub fn decode(r:&mut Reader<'_>,kind:&str)->Result<Value>{use Value::*; Ok(match kind{
    "Byte"=>U(r.array::<1>()?[0] as u64),"SByte"=>I(r.array::<1>()?[0] as i8 as i64),"Bool"=>Bool(r.array::<1>()?[0]!=0),
    "UShort"=>U(u16::from_le_bytes(r.array::<2>()?) as u64),"Short"=>I(i16::from_le_bytes(r.array::<2>()?) as i64),
    "UInt"=>U(u32::from_le_bytes(r.array::<4>()?) as u64),"Int"=>I(i32::from_le_bytes(r.array::<4>()?) as i64),
    "ULong"=>U(u64::from_le_bytes(r.array::<8>()?)),"Long"=>I(i64::from_le_bytes(r.array::<8>()?)),
    "VarUInt"|"VarULong"=>U(r.uint()?),"VarInt"|"VarLong"=>I(r.integer()?),"Float"=>Float(r.f32()?),"Double"=>Double(r.f64()?),
    "String"=>String(r.string()?),"ArraySegmentAndSize"|"BytesAndSize"=>Blob(r.blob()?.map(|v|v.to_vec())),
    "StringArray"=>{let n=r.uint()?;if n>16384{return Err(Error::TooLong);}if n==0{Strings(None)}else{let mut v=Vec::with_capacity((n-1) as usize);for _ in 1..n{v.push(r.string()?);}Strings(Some(v))}},
    "Move"=>{let state=r.array::<1>()?[0];let mut fields=[0.;10];for f in &mut fields{*f=f32::from_le_bytes(r.array::<4>()?);}Move{state,fields}},
    k=>{let n=vector_len(k).ok_or(Error::Invalid)?;let mut v=Vec::with_capacity(n);for _ in 0..n{v.push(r.f32()?);}Floats(v)}
})}
