import sys, pathlib
root = pathlib.Path(sys.argv[1] if len(sys.argv) > 1 else ".")
gs = root / "rust_state/src/bin/game_server_test.rs"
sp = root / "rust_state/src/special.rs"
a = gs.read_text(encoding="utf-8")
b = sp.read_text(encoding="utf-8")

if "fn lucky_open" in a or "fn ensure_lucky" in b:
    sys.exit("FAIL already patched (fully or partly), send a photo of this line")

A1_OLD = 'eprintln!("TERMINAL CLICK player={} id={} act={:?}",p.player.id,sid,&cmd.action);'
A1_NEW = A1_OLD + 'if p.initialized{return self.lucky_open(p,*sid,now);}'

A2_OLD = 'if p.mounted.is_some()&&matches!(&cmd.action,Action::Drag(..)'
A2_NEW = 'if p.player.open_box.map_or(false,|ob|(1000001..1000008).contains(&ob))&&matches!(&cmd.action,Action::Drag(..)'

A3_OLD = ' fn lucky_seat(&mut self,p:&mut Peer,sid:u32,now:f64)->io::Result<()> {'
A3_NEW = (
    ' fn lucky_open(&mut self,p:&mut Peer,id:u32,now:f64)->io::Result<()> {\n'
    '  eprintln!("LUCKY OPEN player={} id={}",p.player.id,id);\n'
    '  self.game.special.ensure_lucky(id);\n'
    '  let b=&self.game.special.boxes[&id];\n'
    '  let msg=self.wire.loot_panel(p.player.id,id,b,&self.game.catalog)?;\n'
    '  p.out.send(vec![msg],now)?;\n'
    '  p.player.open_box=Some(id);\n'
    '  Ok(())\n'
    ' }\n'
    + A3_OLD
)

B1_OLD = 'fn recycler_box()->BoxState{'
B1_NEW = (
    'pub fn ensure_lucky(&mut self,id:u32){if !self.boxes.contains_key(&id){let mut b=Self::recycler_box();b.panel="loot";b.capacity=8;self.boxes.insert(id,b);}}\n'
    ' ' + B1_OLD
)

for text, old, name in ((a, A1_OLD, "game_server_test.rs"), (a, A2_OLD, "game_server_test.rs"),
                        (a, A3_OLD, "game_server_test.rs"), (b, B1_OLD, "special.rs")):
    n = text.count(old)
    if n != 1:
        sys.exit("FAIL anchor in %s (found %d): %s" % (name, n, old[:70]))

a = a.replace(A1_OLD, A1_NEW).replace(A2_OLD, A2_NEW).replace(A3_OLD, A3_NEW)
b = b.replace(B1_OLD, B1_NEW)
gs.write_text(a, encoding="utf-8")
sp.write_text(b, encoding="utf-8")
print("lucky open patched")
print("OK")
