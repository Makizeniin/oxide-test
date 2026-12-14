import sys, pathlib
root = pathlib.Path(sys.argv[1] if len(sys.argv) > 1 else ".")
gs = root / "rust_state/src/bin/game_server_test.rs"
src = gs.read_text(encoding="utf-8")

if "BET ACT" in src:
    print("already patched")
    print("OK")
    sys.exit(0)

old1 = 'eprintln!("TERMINAL CLICK player={} id={}",p.player.id,sid);'
new1 = 'eprintln!("TERMINAL CLICK player={} id={} act={:?}",p.player.id,sid,&cmd.action);'
old2 = "  if matches!(&cmd.action,Action::ExitSeat){if p.initialized{return self.exit_seat(p,now);}return Ok(());}"
new2 = ('  if p.mounted.is_some()&&matches!(&cmd.action,Action::Drag(..)|Action::Split(..)|Action::ExternalDrag(..)|Action::ExternalDrop(..)|Action::Drop(..)|Action::Consume(..)|Action::StopLoot|Action::InteractComponent(..)){eprintln!("BET ACT player={} act={:?}",p.player.id,&cmd.action);}\n'
        + old2)

for old in (old1, old2):
    n = src.count(old)
    if n != 1:
        sys.exit("FAIL anchor (found %d): %s" % (n, old[:70]))

src = src.replace(old1, new1).replace(old2, new2)
gs.write_text(src, encoding="utf-8")
print("log patched")
print("OK")
