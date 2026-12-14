//! Real loopback TCP smoke test. No PlayFab requests, actual accounts or live DB.
use revoked_core::{transport, wire};
use std::{io::{BufRead, BufReader, Read, Write}, net::{SocketAddr, TcpStream}, path::Path, process::{Child, Command, Stdio}, sync::mpsc, thread, time::Duration};
struct Running(Child);
impl Drop for Running { fn drop(&mut self) { let _ = self.0.kill(); let _ = self.0.wait(); } }
#[test]
fn isolated_runtime_tcp_ping_and_prelogin_rejection() { runtime_smoke(false); }
#[test]
fn external_runtime_tcp_ping_and_prelogin_rejection() { runtime_smoke(true); }
fn runtime_smoke(external:bool) {
    let fixture = tempfile::tempdir().unwrap();
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    // Immutable terrain shared, game data copied to allow a real rate edit.
    std::os::unix::fs::symlink(source.join("00_SHARED_STATIC"),fixture.path().join("00_SHARED_STATIC")).unwrap();
    let game_dir=fixture.path().join("01_SURVIVAL_1X_7778");std::fs::create_dir(&game_dir).unwrap();
    for f in std::fs::read_dir(source.join("01_SURVIVAL_1X_7778")).unwrap(){let f=f.unwrap();if f.file_type().unwrap().is_file(){std::fs::copy(f.path(),game_dir.join(f.file_name())).unwrap();}}
    std::fs::write(game_dir.join("server_rates.json"),"{\"gather\":1}").unwrap();
    let db = fixture.path().join("test.sqlite3");
    // An empty SQLite file is enough for startup. No account authentication is attempted.
    std::fs::File::create(&db).unwrap();
    let child = Command::new(env!("CARGO_BIN_EXE_game_server_test"))
        .arg(fixture.path())
        .env("PLAYFAB_TITLE_ID", "A")
        .env("PLAYFAB_SECRET_KEY", "local-smoke-placeholder-not-a-key")
        .env("REVOKED_TEST_ACCOUNTS", "ABC123")
        .env("REVOKED_TEST_PASS_DB", &db)
        .env("REVOKED_TEST_PORT", "0")
        .env("REVOKED_TEST_BIND",if external{"0.0.0.0"}else{"127.0.0.1"})
        .env("REVOKED_TEST_EXTERNAL",if external{"1"}else{"0"})
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped())
        .spawn().unwrap();
    let mut running = Running(child);
    let stderr = running.0.stderr.take().unwrap();
    let (tx,rx) = mpsc::channel();
    let reader = thread::spawn(move || {
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            if tx.send(line).is_err() { break; }
        }
    });
    let first = loop { let line=rx.recv_timeout(Duration::from_secs(15)).expect("runtime did not start"); if !line.starts_with("WILDLIFE layout:") { break line; } };
    let addr: SocketAddr = first.strip_prefix("Isolated Rust game test on ").expect(&first)
        .split(';').next().unwrap().parse().unwrap();
    if external{assert!(addr.ip().is_unspecified());}else{assert!(addr.ip().is_loopback());}
    let addr=SocketAddr::from(([127,0,0,1],addr.port()));
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(3)).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    for i in 0..100 {
        let now = f64::from(i);
        let payload = [now.to_le_bytes(), (now+0.25).to_le_bytes()].concat();
        let ping = wire::message("Mirror.NetworkPingMessage", &payload);
        transport::write_messages(&mut stream, &[&ping], now).unwrap();
        let data = transport::read_frame(&mut stream).unwrap().unwrap();
        let (_, messages) = wire::unbatch(&data).unwrap();
        assert_eq!(messages.len(), 1);
        let pong = messages[0];
        assert_eq!(&pong[..2], &wire::message_id("Mirror.NetworkPongMessage").to_le_bytes());
        assert_eq!(f64::from_le_bytes(pong[2..10].try_into().unwrap()), now);
    }
    // Ready without a verified login must close the connection (never contact PlayFab).
    let ready = wire::message("Mirror.ReadyMessage", &[]);
    transport::write_messages(&mut stream, &[&ready], 100.).unwrap();
    assert!(transport::read_frame(&mut stream).unwrap().is_none());
    // Oversize frames are also rejected without allocation or authentication.
    let mut bad = TcpStream::connect_timeout(&addr, Duration::from_secs(3)).unwrap();
    bad.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    bad.write_all(&u32::MAX.to_be_bytes()).unwrap();
    assert!(transport::read_frame(&mut bad).unwrap().is_none());
    let status=||{let mut s=std::os::unix::net::UnixStream::connect(fixture.path().join("control.sock")).unwrap();s.set_read_timeout(Some(Duration::from_secs(2))).unwrap();s.write_all(b"status\n").unwrap();let mut v=String::new();s.read_to_string(&mut v).unwrap();serde_json::from_str::<serde_json::Value>(&v).unwrap()};
    assert_eq!(status()["resources"],4168);assert_eq!(status()["capacity"],80);assert_eq!(status()["rate"],1.0);assert_eq!(status()["animals"],121);assert_eq!(status()["animal_motion"],false);
    std::fs::write(game_dir.join("server_rates.json"),"{\"gather\":10000}").unwrap();
    let mut changed=false;for _ in 0..30{thread::sleep(Duration::from_millis(100));if status()["rate"]==10000.0{changed=true;break;}}assert!(changed,"rate reload");
    unsafe{libc::kill(running.0.id() as i32,libc::SIGTERM);}
    let mut exited=false;for _ in 0..50{if let Some(code)=running.0.try_wait().unwrap(){assert!(code.success());exited=true;break;}thread::sleep(Duration::from_millis(100));}assert!(exited,"graceful stop");
    assert!(!fixture.path().join("control.sock").exists());
    drop(running);
    drop(rx);
    reader.join().unwrap();
    assert!(!fixture.path().join("rust_test_players_v1.json").exists());
}
