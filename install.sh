#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "$0")"
[[ $(basename "$PWD") == REVOKED_17735E && $(id -u) -ne 0 ]] || { echo 'Используйте отдельную папку REVOKED_17735E от opc'; exit 1; }
umask 077
[[ -x target/release/game_server_test ]] || { echo 'Бинарник отсутствует; соберите исходники'; exit 1; }
# Do not stop unrelated services or overwrite an existing initialized instance.
if [[ ! -f .fresh_initialized ]]; then
  python3 - <<'PY'
import socket
for address,port in [('0.0.0.0',7806),('127.0.0.1',18767)]:
    with socket.socket() as s:
        try:s.bind((address,port))
        except OSError:raise SystemExit(f'Порт {port} занят; освобождать чужой порт автоматически нельзя')
PY
fi
python3 bot/configure_fresh.py
bash service/install_test_services.sh
systemctl --user start revoked-17735e-game.service revoked-17735e-bot.service
systemctl --user --no-pager status revoked-17735e-game.service revoked-17735e-bot.service
