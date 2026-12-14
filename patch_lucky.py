import sys, pathlib
root = pathlib.Path(sys.argv[1] if len(sys.argv) > 1 else "REVOKED_8877_SMOOTH_AC_SOURCE")
nw = root / "rust_state/src/network_wire.rs"
gs = root / "rust_state/src/bin/game_server_test.rs"

def sub(path, old, new):
    s = path.read_text(encoding="utf-8")
    n = s.count(old)
    if n != 1:
        sys.exit("ANCHOR MISMATCH in %s (found %d): %s" % (path.name, n, old[:60]))
    path.write_text(s.replace(old, new), encoding="utf-8")

if "fn lucky_objects" not in nw.read_text(encoding="utf-8"):
    sub(nw, "pub struct NetworkWire{protocol:Protocol,resources:Resources}",
        "pub struct NetworkWire{protocol:Protocol,resources:Resources,lucky:Vec<Vec<u8>>}")
    sub(nw, "or_insert(v);}r}})}", "or_insert(v);}r},lucky:lucky_objects(dir)})}")
    sub(nw, "pub fn scene(&self)->&str{&self.protocol.scene}",
        "pub fn scene(&self)->&str{&self.protocol.scene}\n pub fn lucky_spawns(&self)->&[Vec<u8>]{&self.lucky}")
    sub(nw, "pub fn scene_object()->io::Result<Vec<u8>>{",
        "#[derive(Deserialize)]struct LuckyItem{#[serde(rename=\"sceneId\")]scene_id:Option<u64>,local_pos:Option<[f64;3]>,local_rot:Option<[f64;4]>,local_scale:Option<[f64;3]>}\n"
        "/// Lucky wheel and terminals: scene objects, spawned by sceneId.\n"
        "fn lucky_objects(dir:&Path)->Vec<Vec<u8>>{let items:Vec<LuckyItem>=match read(&dir.join(\"lucky_wheel_scene.json\")){Ok(v)=>v,Err(_)=>return Vec::new()};"
        "items.iter().enumerate().filter_map(|(i,it)|{let sid=it.scene_id?;let p=it.local_pos?;let r=it.local_rot?;let s=it.local_scale.map(|v|v[0]).unwrap_or(1.);spawn(1000001+i as u32,sid,0,p,r,s,&[]).ok()}).collect()}\n"
        "pub fn scene_object()->io::Result<Vec<u8>>{")
if "lucky_spawns" not in gs.read_text(encoding="utf-8"):
    sub(gs, "network_wire::scene_object()?];\n  for b in self.bots.values()",
        "network_wire::scene_object()?];batch.extend(self.wire.lucky_spawns().iter().cloned());\n  for b in self.bots.values()")
    sub(gs, "let batch=vec![start,network_wire::scene_object()?,own,finish];",
        "let mut batch=vec![start,network_wire::scene_object()?];batch.extend(self.wire.lucky_spawns().iter().cloned());batch.push(own);batch.push(finish);")
print("OK")
