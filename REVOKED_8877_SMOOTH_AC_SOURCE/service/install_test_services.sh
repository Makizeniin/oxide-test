#!/usr/bin/env bash
set -euo pipefail
root=$(cd -- "$(dirname -- "$0")/.." && pwd -P)
[[ $(basename "$root") == REVOKED_17735E && "$root" =~ ^/[A-Za-z0-9_./-]+$ && $(id -u) -ne 0 ]] || { echo 'Запускайте из REVOKED_17735E пользователем opc, не root'; exit 1; }
[[ -x "$root/target/release/game_server_test" && -f "$root/.fresh_initialized" && -f "$root/test_access.sqlite3" ]] || { echo 'Сначала bash install.sh'; exit 1; }
units="$HOME/.config/systemd/user"; mkdir -p "$units"
for unit in revoked-17735e-game revoked-17735e-bot; do
  file="$units/$unit.service"
  if [[ -e "$file" ]] && ! grep -Fxq "WorkingDirectory=$root" "$file"; then echo "Конфликт $file"; exit 1; fi
done
for f in game.env bot.env; do [[ -f "$root/$f" && ! -L "$root/$f" ]]; chmod 600 "$root/$f"; done
cat > "$units/revoked-17735e-game.service" <<UNIT
[Unit]
Description=REVOKED 17735E game server (separate wipe)
After=network-online.target
[Service]
Type=simple
WorkingDirectory=$root
EnvironmentFile=$root/game.env
Environment=REVOKED_TEST_PASS_DB=$root/test_access.sqlite3
ExecStart=$root/target/release/game_server_test $root
Restart=on-failure
RestartSec=5
TimeoutStopSec=45
UMask=0077
NoNewPrivileges=true
[Install]
WantedBy=default.target
UNIT
cat > "$units/revoked-17735e-bot.service" <<UNIT
[Unit]
Description=REVOKED 17735E Telegram and WebApp
After=network-online.target
[Service]
Type=simple
WorkingDirectory=$root
EnvironmentFile=$root/bot.env
ExecStart=/usr/bin/python3 $root/bot/main.py
Restart=on-failure
RestartSec=5
TimeoutStopSec=15
UMask=0077
NoNewPrivileges=true
[Install]
WantedBy=default.target
UNIT
systemctl --user daemon-reload
systemctl --user enable revoked-17735e-game.service revoked-17735e-bot.service
