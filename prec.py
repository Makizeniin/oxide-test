import os, shutil, sys
root = sys.argv[1] if len(sys.argv) > 1 else "rust_state"
srv = os.path.join(root, "src", "bin", "game_server_test.rs")
if not os.path.isfile(srv) or not os.path.isfile(os.path.join(root, "Cargo.toml")):
    sys.exit("неверный путь к rust_state")
t = open(srv, encoding="utf-8").read()
if "RECYC" in t:
    sys.exit("RECYC уже применён")
A = "let mut runtime=Runtime{"
if t.count(A) != 1:
    sys.exit("якорь найден %d раз (нужен 1), ничего не записано" % t.count(A))
B = '''// RECYC: переработчики монументов (координаты из сцены клиента)
 {const R:[(&str,[f64;3],f64);7]=[
  ("Завод (город)",[-275.86,12.67,-26.06],354.0),
  ("АЭС",[997.44,23.99,377.24],241.6),
  ("Заправка 1",[-650.62,4.40,444.47],0.7),
  ("Заправка 2",[78.07,15.50,-756.22],42.9),
  ("Заправка 3",[488.46,39.50,578.00],140.1),
  ("Шахтёр (примерно)",[262.40,7.50,336.60],355.4),
  ("Лесник (примерно)",[-959.10,34.00,290.30],36.9)];
  for (name,pos,yaw) in R{match game.special.spawn_recycler(&mut game.world,pos,yaw){Ok(id)=>eprintln!("RECYCLER seeded {name} id={id}"),Err(e)=>eprintln!("RECYCLER skip {name}: {e}")}}}
 '''
n = t.replace(A, B + A, 1)
shutil.copy2(srv, srv + ".pre_recyc")
open(srv, "w", encoding="utf-8").write(n)
print("OK: RECYC применён")
