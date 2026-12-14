cd /workspaces/oxide-test/REVOKED_8877_SMOOTH_AC_SOURCE
F="$HOME/avis_game.env"
if [ ! -s "$F" ]; then
  read -p "Title ID (korotkiy): " T
  read -s -p "Secret Key (ne viden): " K; echo
  if [ ${#T} -gt 8 ]  [ -z "$T" ]  [ -z "$K" ]; then echo OSHIBKA VVODA; exit 1; fi
  (umask 077; printf 'PLAYFAB_TITLE_ID=%s\nPLAYFAB_SECRET_KEY=%s\n' "$T" "$K" > "$F")
fi
grep -q lucky_wheel_scene target/release/game_server_test || { echo NET PATCHA, SOBERI; exit 1; }
set -a; . "$F"; set +a
export REVOKED_FRESH_INSTANCE=1 REVOKED_TEST_PORT=7806
export REVOKED_TEST_BIND=0.0.0.0 REVOKED_TEST_EXTERNAL=1
export REVOKED_TEST_PASS_DB="$PWD/test_access.sqlite3"
PYTHONPATH=bot python3 -c "from pathlib import Path; from tg_store import TelegramStore; TelegramStore(Path('test_access.sqlite3'))"
echo ZAPUSK SERVERA
./target/release/game_server_test .
echo SERVER OSTANOVLEN
