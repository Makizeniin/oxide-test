import os, shutil
g = "rust_state/src/bin/game_server_test.rs"
o = g + ".prewheellog"
if not os.path.exists(o):
    shutil.copy(g, o)
shutil.copy(o, g)
s = open(g, encoding="utf-8").read()
A = "    Action::InteractComponent(_,_)=>return Ok(()),"
assert s.count(A) == 1, "anchor not found"
B = '    Action::Pickup(id)|Action::InteractComponent(id,_) if (1000001u32..=1000007u32).contains(id)=>{eprintln!("WHEEL CLICK id={} action={:?}",id,cmd.action);return Ok(());},\n' + A
s = s.replace(A, B)
open(g, "w", encoding="utf-8").write(s)
print("WHEEL LOG PATCHED")
