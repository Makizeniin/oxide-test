#!/bin/bash
#DEVACC
export AVIS_DEV_ACCOUNTS=5577930F4A7DA355
# Сервер + туннель Pinggy + ревизия + заливка в PlayFab. Сам перезапускает туннель.
cd /workspaces/oxide-test/REVOKED_8877_SMOOTH_AC_SOURCE || { echo "FAIL: нет папки проекта"; exit 1; }
[ -z "$PLAYFAB_SECRET_KEY" ] && [ -f "$HOME/.playfab_key" ] && export PLAYFAB_SECRET_KEY=$(tr -d "[:space:]" < "$HOME/.playfab_key")
[ -n "$PLAYFAB_SECRET_KEY" ] || { echo "FAIL: нет ключа, см. ~/.playfab_key"; exit 1; }
export PLAYFAB_TITLE_ID=${PLAYFAB_TITLE_ID:-1B2B42}

start_server() {
  if pgrep -f target/release/game_server_test >/dev/null; then
    echo "сервер уже работает"
  else
    REVOKED_COLD_DPS=1.5 REVOKED_COLD_UP=6 REVOKED_STAB_COLLAPSE=1 REVOKED_STAB_H=0.7 REVOKED_STAB_MIN=0.25 REVOKED_FRESH_INSTANCE=1 REVOKED_TEST_ACCOUNTS=5577930F4A7DA355 REVOKED_TEST_PASS_DB=./test_pass.db REVOKED_TEST_PORT=7806 REVOKED_TEST_BIND=0.0.0.0 REVOKED_TEST_EXTERNAL=1 REVOKED_TEST_SOCIAL=1 REVOKED_LIVE_CONFIG=0 REVOKED_TEST_REPORT=0 nohup ./target/release/game_server_test . > server.log 2>&1 &
    sleep 3
    echo "сервер запущен"
  fi
}

publish() {
  pkill -f "R0:localhost:7806" 2>/dev/null
  sleep 1
  : > pinggy.log
  nohup ssh -tt -p 443 -o StrictHostKeyChecking=no -o ServerAliveInterval=30 -R0:localhost:7806 tcp@a.pinggy.io > pinggy.log 2>&1 &
  HOST=""; PORT=""
  for i in $(seq 1 20); do
    sleep 1
    L=$(grep -o 'tcp://[a-zA-Z0-9.-]*:[0-9]*' pinggy.log | tail -1)
    if [ -n "$L" ]; then HOST=$(echo "$L" | sed 's#tcp://##; s#:[0-9]*$##'); PORT=$(echo "$L" | sed 's#.*:##'); break; fi
  done
  [ -n "$PORT" ] || { echo "FAIL: Pinggy не дал адрес, смотри pinggy.log"; return 1; }
  echo "туннель $HOST:$PORT"
  IP=$(getent ahostsv4 "$HOST" | awk 'NR==1{print $1}')
  [ -n "$IP" ] || { echo "FAIL: нет IPv4 для $HOST"; return 1; }
  timeout 5 bash -c "echo > /dev/tcp/$HOST/$PORT" || { echo "FAIL: порт $PORT закрыт, не заливаю"; return 1; }
  echo "IPv4 $IP, порт открыт"
  python3 playfab/generate_17735e.py "$IP" >/dev/null
  sed -i "s/port:7806,name/port:7806,pub:$PORT,name/; s/ip:cfg.ip,port:cfg.port,name/ip:cfg.ip,port:cfg.pub,name/" playfab/REVISION_17735E.js
  grep -q "pub:$PORT" playfab/REVISION_17735E.js || { echo "FAIL: pub:$PORT не попал в ревизию"; return 1; }
  python3 - <<'PY'
import json, os, urllib.request, urllib.error
t = os.environ["PLAYFAB_TITLE_ID"]
k = os.environ["PLAYFAB_SECRET_KEY"]
code = open("playfab/REVISION_17735E.js", encoding="utf-8").read()
body = json.dumps({"Files": [{"Filename": "CloudScript.js", "FileContents": code}], "Publish": True}).encode()
req = urllib.request.Request("https://%s.playfabapi.com/Admin/UpdateCloudScript" % t, data=body, headers={"Content-Type": "application/json", "X-SecretKey": k})
try:
    r = urllib.request.urlopen(req, timeout=30)
    d = json.loads(r.read().decode())
    print("PlayFab OK, ревизия", d.get("data", {}).get("Revision"))
except urllib.error.HTTPError as e:
    print("PlayFab ОШИБКА", e.code, e.read().decode()[:300])
PY
  return 0
}

if [ "$1" = "watch" ]; then
  while true; do
    sleep 20
    start_server >/dev/null
    pgrep -f "R0:localhost:7806" >/dev/null || { echo "$(date +%T) туннель упал, поднимаю"; publish; }
  done
fi

start_server
publish || exit 1
pkill -f "start_remote.sh watch" 2>/dev/null
nohup bash "$0" watch > watch.log 2>&1 &
echo "ГОТОВО: закрой игру полностью и открой заново. Слежение за туннелем включено (watch.log)"
