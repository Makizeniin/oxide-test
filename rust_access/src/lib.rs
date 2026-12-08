//! Read-only V3 entitlement resolver. Caller MUST supply a verified PlayFab identity.
//! No schema creation, migration, granting, linking or authentication is performed here.
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use std::{path::Path,time::Duration};
#[derive(Debug, PartialEq)]
pub enum State { Unlinked, OtherAccount, Pending, Active(Option<f64>), Expired(f64) }
#[derive(Debug)]
pub enum Error { Invalid, Conflict, Database(rusqlite::Error) }
impl From<rusqlite::Error> for Error { fn from(e: rusqlite::Error)->Self {Self::Database(e)} }
fn valid(s:&str)->bool { !s.is_empty() && s.len()<=128 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.*:-".contains(&b)) }
pub fn open(path:&Path)->Result<Connection,Error> {
    let db=Connection::open_with_flags(path,OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    db.busy_timeout(Duration::from_secs(6))?;
    db.pragma_update(None,"query_only",true)?;
    Ok(db)
}
pub fn status(db:&mut Connection, verified:&str, now:f64)->Result<State,Error> {
    let account=verified.trim();
    if !valid(account) || !now.is_finite() {return Err(Error::Invalid);}
    let tx=db.transaction_with_behavior(TransactionBehavior::Deferred)?;
    let casefold=account.len()==16 && account.bytes().all(|b|b.is_ascii_hexdigit());
    let owner={
        let mut stmt=tx.prepare(if casefold {"SELECT DISTINCT telegram_id FROM tg_v3_links WHERE account=? COLLATE NOCASE"} else {"SELECT DISTINCT telegram_id FROM tg_v3_links WHERE account=?"})?;
        let mut rows=stmt.query([account])?;
        let one:Option<String>=rows.next()?.map(|r|r.get(0)).transpose()?;
        if rows.next()?.is_some(){return Err(Error::Conflict);} one
    };
    let result=if let Some(uid)=owner {
        let primary: String = tx.query_row(
            "SELECT account FROM tg_v3_links WHERE telegram_id=? ORDER BY linked_at,account LIMIT 1",
            [&uid], |row| row.get(0),
        )?;
        let is_primary = if casefold { primary.eq_ignore_ascii_case(account) } else { primary == account };
        if !is_primary {
            tx.commit()?;
            return Ok(State::OtherAccount);
        }
        let pass:Option<(Option<f64>,i64)>=tx.query_row("SELECT expires,permanent FROM tg_v3_passes WHERE telegram_id=?",[uid],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
        match pass {
            None=>State::Pending,Some((_,p)) if p!=0=>State::Active(None),Some((None,_))=>State::Pending,
            Some((Some(x),_)) if !x.is_finite()=>return Err(Error::Invalid),
            Some((Some(x),_)) if x>now=>State::Active(Some(x)),Some((Some(x),_))=>State::Expired(x),
        }
    }else{State::Unlinked};
    tx.commit()?; Ok(result)
}
const LINK_CODE_TTL: f64 = 600.;

/// Issue a ten-minute, one-use link code for an already verified account.
/// The caller must enforce verified identity, allowlist and private delivery.
/// Uses the same V3 tables and exact case policy as the Python bot.
pub fn issue_link_code(path:&Path,verified:&str,now:f64)->Result<Option<String>,Error>{
 use std::io::Read;
 if !valid(verified)||!now.is_finite()||now<0.{return Err(Error::Invalid);}
 let mut db=Connection::open_with_flags(path,OpenFlags::SQLITE_OPEN_READ_WRITE)?;
 db.busy_timeout(Duration::from_secs(6))?;
 let tx=db.transaction_with_behavior(TransactionBehavior::Immediate)?;
 let casefold=verified.len()==16&&verified.bytes().all(|b|b.is_ascii_hexdigit());
 let owners:i64=tx.query_row(if casefold{"SELECT COUNT(DISTINCT telegram_id) FROM tg_v3_links WHERE account=? COLLATE NOCASE"}else{"SELECT COUNT(DISTINCT telegram_id) FROM tg_v3_links WHERE account=?"},[verified],|r|r.get(0))?;
 if owners>1{return Err(Error::Conflict);}if owners==1{return Ok(None);}
 let old:Option<(String,f64)>=tx.query_row("SELECT code,expires FROM tg_v3_codes WHERE account=?",[verified],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
 let previous_code=match old{
  Some((code,expires)) if expires>now=>return Ok(Some(code)),
  Some((code,_))=>Some(code),
  None=>None,
 };
 let mut entropy=std::fs::File::open("/dev/urandom").map_err(|_|Error::Invalid)?;
 const ALPHABET:&[u8;32]=b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
 for _ in 0..30{
  let mut random=[0u8;5];entropy.read_exact(&mut random).map_err(|_|Error::Invalid)?;
  let code:String=random.into_iter().map(|x|ALPHABET[(x&31)as usize]as char).collect();
  if previous_code.as_ref()==Some(&code){continue;}
  let result=tx.execute("INSERT INTO tg_v3_codes(account,code,expires,issued_at) VALUES(?1,?2,?3,?4) ON CONFLICT(account) DO UPDATE SET code=excluded.code,expires=excluded.expires,issued_at=excluded.issued_at",rusqlite::params![verified,code,now+LINK_CODE_TTL,now]);
  match result{Ok(_)=>{tx.commit()?;return Ok(Some(code));},Err(rusqlite::Error::SqliteFailure(e,_)) if e.extended_code==rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE=>continue,Err(e)=>return Err(e.into())}
 }Err(Error::Invalid)
}
#[cfg(test)] mod tests {
 use super::*;
 #[test]
 fn reuses_valid_code_without_renewing_it() {
     let directory = tempfile::tempdir().unwrap();
     let path = directory.path().join("access.sqlite3");
     let db = Connection::open(&path).unwrap();
     db.execute_batch("CREATE TABLE tg_v3_links (telegram_id TEXT, account TEXT);
         CREATE TABLE tg_v3_codes (account TEXT PRIMARY KEY, code TEXT, expires REAL, issued_at REAL);
         INSERT INTO tg_v3_codes VALUES ('TestAccount', 'ABCDE', 1600, 1000);").unwrap();

     for now in [1570., 1599., 1599.75] {
         assert_eq!(issue_link_code(&path, "TestAccount", now).unwrap().as_deref(), Some("ABCDE"));
     }
     let lifetime: (f64, f64) = db.query_row("SELECT issued_at, expires FROM tg_v3_codes", [], |row| {
         Ok((row.get(0)?, row.get(1)?))
     }).unwrap();
     assert_eq!(lifetime, (1000., 1600.));
 }
 #[test]fn primary_account_keeps_pass_and_case_conflicts_are_rejected(){
  let mut db=Connection::open_in_memory().unwrap();
  db.execute_batch("CREATE TABLE tg_v3_links(telegram_id TEXT, account TEXT UNIQUE, linked_at REAL); CREATE TABLE tg_v3_passes(telegram_id TEXT PRIMARY KEY,expires REAL,permanent INTEGER,updated_at REAL); INSERT INTO tg_v3_links VALUES('1','ABCDEF0123456789',1),('1','Other',1),('3','Pending',1); INSERT INTO tg_v3_passes VALUES('1',100,0,1);").unwrap();
  assert_eq!(status(&mut db,"abcdef0123456789",99.).unwrap(),State::Active(Some(100.)));
  assert_eq!(status(&mut db,"ABCDEF0123456789",100.).unwrap(),State::Expired(100.));
  assert_eq!(status(&mut db,"Other",99.).unwrap(),State::OtherAccount);
  assert_eq!(status(&mut db,"other",1.).unwrap(),State::Unlinked);
  assert_eq!(status(&mut db,"Pending",1.).unwrap(),State::Pending);
  db.execute("UPDATE tg_v3_passes SET permanent=1",[]).unwrap();
  assert_eq!(status(&mut db,"ABCDEF0123456789",200.).unwrap(),State::Active(None));
  assert_eq!(status(&mut db,"Other",200.).unwrap(),State::OtherAccount);
  db.execute("INSERT INTO tg_v3_links VALUES('2','abcdef0123456789',1)",[]).unwrap();
  assert!(matches!(status(&mut db,"abcdef0123456789",1.),Err(Error::Conflict)));
 }
}
