//! Cross-language contract: Python V3 bot and Rust share the isolated SQLite copy.
use revoked_access::{issue_link_code,open,status,State};
use std::{path::Path,process::Command,time::{SystemTime,UNIX_EPOCH}};
fn py(bot:&Path,code:&str,args:&[&str]){
 let out=Command::new("python3").arg("-c").arg(code).args(args).env("PYTHONPATH",bot).env("PYTHONDONTWRITEBYTECODE","1").output().unwrap();
 assert!(out.status.success(),"Python V3 test: {}",String::from_utf8_lossy(&out.stderr));
}
#[test]
fn rust_code_python_link_grant_and_revoke(){
 let d=tempfile::tempdir().unwrap_or_else(|_|panic!("temporary directory"));let db=d.path().join("test_access.sqlite3");let path=db.to_str().unwrap();
 let bot=Path::new(env!("CARGO_MANIFEST_DIR")).join("../bot");
 py(&bot,"import sys; from tg_store import TelegramStore; TelegramStore(sys.argv[1])",&[path]);
 let now=SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs_f64();let account="ABCDEF0123456789";
 let code=issue_link_code(&db,account,now).unwrap().unwrap();assert_eq!(code.len(),5);assert_eq!(issue_link_code(&db,account,now+1.).unwrap(),Some(code.clone()));
 py(&bot,"import sys; from tg_store import TelegramStore; import tg_link_access as a; s=TelegramStore(sys.argv[1]); assert a.link_by_code(s,'12345',sys.argv[2])==sys.argv[3]; a.grant_account(s,sys.argv[3],'7d','test')",&[path,&code,account]);
 assert!(matches!(status(&mut open(&db).unwrap(),account,now).unwrap(),State::Active(Some(_))));
 assert_eq!(issue_link_code(&db,account,now).unwrap(),None);
 let second="0011223344556677";let code2=issue_link_code(&db,second,now).unwrap().unwrap();
 py(&bot, r#"
import sys
from tg_store import TelegramStore
import tg_link_access as access
store = TelegramStore(sys.argv[1])
code = sys.argv[2]
try:
    access.link_by_code(store, '12345', code)
except ValueError as error:
    assert 'уже привязан' in str(error)
else:
    raise AssertionError('buyer linked a second game account')
access.link_by_code(store, '23456', code)
"#, &[path,&code2]);
 assert_eq!(status(&mut open(&db).unwrap(),second,now).unwrap(),State::Pending);
 py(&bot,"import sys; from tg_store import TelegramStore; import tg_link_access as a; s=TelegramStore(sys.argv[1]); a.revoke_account(s,sys.argv[2],'test')",&[path,account]);
 assert!(matches!(status(&mut open(&db).unwrap(),account,now+10.).unwrap(),State::Expired(_)));
 assert_eq!(status(&mut open(&db).unwrap(),second,now+10.).unwrap(),State::Pending);
}

#[test]
fn rust_issued_code_expires_in_python_at_ten_minutes() {
    let directory = tempfile::tempdir().unwrap();
    let db = directory.path().join("test_access.sqlite3");
    let path = db.to_str().unwrap();
    let bot = Path::new(env!("CARGO_MANIFEST_DIR")).join("../bot");
    let account = "ABCDEF0123456789";
    let issued = 1000.;
    let expiry = issued + 600.;
    py(&bot, "import sys; from tg_store import TelegramStore; TelegramStore(sys.argv[1])", &[path]);

    let original = issue_link_code(&db, account, issued).unwrap().unwrap();
    assert_eq!(issue_link_code(&db, account, expiry - 0.25).unwrap().as_deref(), Some(original.as_str()));
    py(&bot, r#"
import sys
from tg_store import TelegramStore
import tg_link_access as access
path, account, original, expiry = sys.argv[1:]
store = TelegramStore(path)
expiry = float(expiry)
assert access.code_for_login(store, account, now=expiry-0.25) == original
try:
    access.link_by_code(store, '12345', original, now=expiry)
except ValueError as error:
    assert 'Код неверный или истёк' in str(error)
else:
    raise AssertionError('expired link code accepted')
"#, &[path, account, &original, &expiry.to_string()]);

    let replacement = issue_link_code(&db, account, expiry).unwrap().unwrap();
    assert_ne!(replacement, original);
    py(&bot, r#"
import sys
from tg_store import TelegramStore
import tg_link_access as access
path, account, replacement, expiry = sys.argv[1:]
store = TelegramStore(path)
now = float(expiry) + 599.75
assert access.link_by_code(store, '12345', replacement, now=now) == account
try:
    access.link_by_code(store, '23456', replacement, now=now)
except ValueError as error:
    assert 'Код неверный или истёк' in str(error)
else:
    raise AssertionError('used link code accepted')
"#, &[path, account, &replacement, &expiry.to_string()]);
}
