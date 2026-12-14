import sys, json, pathlib
root = pathlib.Path(sys.argv[1] if len(sys.argv) > 1 else "REVOKED_8877_SMOOTH_AC_SOURCE")
gs = root / "rust_state/src/bin/game_server_test.rs"
js = root / "01_SURVIVAL_1X_7778/lucky_wheel_scene.json"
SEATS = [{"sceneId": 14923768562913155599, "local_pos": [0.1, 0.16, -0.375], "local_rot": [-0.0, 0.7071066, -0.0, 0.7071069], "local_scale": [1.0, 1.0, 1.0], "name": "seat"}, {"sceneId": 14923768565930785773, "local_pos": [0.1, 0.16, 0.375], "local_rot": [-0.0, 0.7071066, -0.0, 0.7071069], "local_scale": [1.0, 1.0, 1.0], "name": "seat"}, {"sceneId": 14923768564371151353, "local_pos": [0.1, 0.16, -0.375], "local_rot": [0.0, 0.7071068, 0.0, 0.7071068], "local_scale": [1.0, 1.0, 1.0], "name": "seat"}, {"sceneId": 14923768565678594279, "local_pos": [0.1, 0.16, 0.375], "local_rot": [0.0, 0.7071068, 0.0, 0.7071068], "local_scale": [1.0, 1.0, 1.0], "name": "seat"}, {"sceneId": 14923768564265196996, "local_pos": [0.1, 0.16, 0.375], "local_rot": [0.0, 0.7071068, 0.0, 0.7071068], "local_scale": [1.0, 1.0, 1.0], "name": "seat"}, {"sceneId": 14923768564161368043, "local_pos": [0.1, 0.16, -0.375], "local_rot": [0.0, 0.7071068, 0.0, 0.7071068], "local_scale": [1.0, 1.0, 1.0], "name": "seat"}]

def sub(path, old, new):
    s = path.read_text(encoding="utf-8")
    n = s.count(old)
    if n != 1:
        sys.exit("FAIL anchor in %s (found %d): %s" % (path.name, n, old[:70]))
    path.write_text(s.replace(old, new), encoding="utf-8")

data = json.loads(js.read_text(encoding="utf-8"))
if not isinstance(data, list):
    sys.exit("FAIL lucky_wheel_scene.json is not a list")
have = [i for i, d in enumerate(data) if isinstance(d, dict) and d.get("sceneId") == SEATS[0]["sceneId"]]
if have:
    base = 1000001 + have[0]
    print("seats already in json, netId start", base)
else:
    base = 1000001 + len(data)
    data.extend(SEATS)
    js.write_text(json.dumps(data, indent=1), encoding="utf-8")
    print("seats added to json, netId start", base)
last = base + 5
src = gs.read_text(encoding="utf-8")
if "fn lucky_seat" in src:
    print("rust already patched")
else:
    sub(gs, "  if matches!(&cmd.action,Action::ExitSeat){if p.initialized{return self.exit_seat(p,now);}return Ok(());}",
        "  if let Action::Pickup(sid)|Action::InteractComponent(sid,_)=&cmd.action{if (%d..=%d).contains(sid){if p.initialized{return self.lucky_seat(p,*sid,now);}return Ok(());}if (1000001..%d).contains(sid){eprintln!(\"TERMINAL CLICK player={} id={}\",p.player.id,sid);}}\n"
        "  if matches!(&cmd.action,Action::ExitSeat){if p.initialized{return self.exit_seat(p,now);}return Ok(());}" % (base, last, base))
    sub(gs, " fn mount(&mut self,p:&mut Peer,id:u32,now:f64)->io::Result<()> {",
        " fn lucky_seat(&mut self,p:&mut Peer,sid:u32,now:f64)->io::Result<()> {\n"
        "  eprintln!(\"SEAT CLICK player={} seat={}\",p.player.id,sid);\n"
        "  if p.mounted.is_some(){return Ok(());}\n"
        "  p.out.send(vec![self.wire.rpc(p.player.id,\"Oxide.PlayerInteraction$$RpcMountSeat\",&[wire::Value::U(sid.into())])?],now)\n"
        " }\n"
        " fn mount(&mut self,p:&mut Peer,id:u32,now:f64)->io::Result<()> {")
    sub(gs, "let Some(id)=p.mounted.take()else{return Ok(());};",
        "let Some(id)=p.mounted.take()else{let up=p.player.position.map(|x|x as f32).to_vec();p.out.send(vec![self.wire.rpc(p.player.id,\"Oxide.PlayerManager$$RpcDismountSeat\",&[wire::Value::Floats(up),wire::Value::Floats(vec![0.;3])])?],now)?;return Ok(());};")
    print("rust patched, seat ids", base, last)
print("OK")
