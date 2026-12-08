#!/usr/bin/env bash
# 冒烟：临时端口 + 临时库起服务 → 登录 → 协议列表 → 建设备/分组/点位 → 读值 → 系统信息 → 关闭。
# 用法：scripts/smoke.sh [port]   （默认 18099）
set -euo pipefail
PORT="${1:-18099}"
DIR="$(mktemp -d)"
export LOTUS_DB="$DIR/lotus.db" LOTUS_PORT="$PORT" LOTUS_LOG_LEVEL=warn
BIN="${BIN:-target/debug/lotus-bridge}"

"$BIN" >"$DIR/server.log" 2>&1 &
PID=$!
trap 'kill $PID 2>/dev/null; echo "--- server log ---"; cat "$DIR/server.log"' EXIT
for i in $(seq 1 50); do curl -sf "http://127.0.0.1:$PORT/api/health" >/dev/null 2>&1 && break; sleep 0.2; done

B="http://127.0.0.1:$PORT/api"
j() { python3 -c 'import json,sys; d=json.load(sys.stdin); print(json.dumps(d.get("data") if len(sys.argv)<2 else d, ensure_ascii=False))' "$@"; }

echo "## login"
TOKEN=$(curl -sf -X POST "$B/auth/login" -H 'content-type: application/json' -d '{"username":"admin","password":"admin"}' | python3 -c 'import json,sys; print(json.load(sys.stdin)["data"]["token"])')
H="authorization: Bearer $TOKEN"
echo "token: ${TOKEN:0:20}…"

echo "## 401 without token"
curl -s -o /dev/null -w '%{http_code}\n' "$B/devices"

echo "## protocols"
curl -sf "$B/protocols" -H "$H" | python3 -c 'import json,sys; print([p["name"] for p in json.load(sys.stdin)["data"]])'

echo "## create device (modbus-tcp, config validated by schema)"
DEV=$(curl -sf -X POST "$B/devices" -H "$H" -H 'content-type: application/json' \
  -d '{"name":"smoke-rtu","protocol":"modbus-tcp","config":{"host":"127.0.0.1","port":15020,"unitId":1,"timeoutMs":500}}')
DID=$(echo "$DEV" | python3 -c 'import json,sys; print(json.load(sys.stdin)["data"]["id"])')
echo "device id=$DID"

echo "## reject bad device config"
curl -s -X POST "$B/devices" -H "$H" -H 'content-type: application/json' -d '{"name":"bad","protocol":"modbus-tcp","config":{"port":"x"}}' | j x

echo "## create group + points"
GID=$(curl -sf -X POST "$B/groups" -H "$H" -H 'content-type: application/json' \
  -d "{\"deviceId\":$DID,\"name\":\"g1\",\"intervalMs\":1000}" | python3 -c 'import json,sys; print(json.load(sys.stdin)["data"]["id"])')
curl -sf -X POST "$B/points/batch" -H "$H" -H 'content-type: application/json' \
  -d "{\"groupId\":$GID,\"points\":[{\"name\":\"温度\",\"address\":\"3!0\",\"decode\":{\"type\":\"i16\",\"scale\":0.1},\"rw\":\"r\"},{\"name\":\"开关\",\"address\":\"0!3\",\"decode\":{\"type\":\"bool\"},\"rw\":\"rw\"}]}" | j

echo "## devices list carries status (offline expected — nothing on 15020)"
sleep 1.5
curl -sf "$B/devices" -H "$H" | python3 -c 'import json,sys; print([(d["name"],d["status"],d["pointCount"]) for d in json.load(sys.stdin)["data"]])'

echo "## install exec plugin and create a device with it"
curl -sf -X POST "$B/plugins" -H "$H" -H 'content-type: application/json' \
  -d '{"name":"random-demo","kind":"protocol","command":"python3 plugins/examples/random_value.py"}' | j
PID2=$(curl -sf -X POST "$B/devices" -H "$H" -H 'content-type: application/json' \
  -d '{"name":"smoke-plugin","protocol":"random-demo","config":{"min":10,"max":20}}' | python3 -c 'import json,sys; print(json.load(sys.stdin)["data"]["id"])')
GID2=$(curl -sf -X POST "$B/groups" -H "$H" -H 'content-type: application/json' \
  -d "{\"deviceId\":$PID2,\"name\":\"g\",\"intervalMs\":500}" | python3 -c 'import json,sys; print(json.load(sys.stdin)["data"]["id"])')
PT=$(curl -sf -X POST "$B/points" -H "$H" -H 'content-type: application/json' \
  -d "{\"groupId\":$GID2,\"name\":\"r\",\"address\":\"any\",\"rw\":\"r\"}" | python3 -c 'import json,sys; print(json.load(sys.stdin)["data"]["id"])')
sleep 2
echo "## point value via exec plugin (expect 10..20)"
curl -sf "$B/points/$PT/value" -H "$H" | j
curl -sf "$B/devices" -H "$H" | python3 -c 'import json,sys; print([(d["name"],d["status"]) for d in json.load(sys.stdin)["data"]])'

echo "## alarm rule + system info"
curl -sf -X POST "$B/alarm-rules" -H "$H" -H 'content-type: application/json' -d "{\"pointId\":$PT,\"level\":\"critical\",\"max\":19}" | j
curl -sf "$B/system/info" -H "$H" | j

echo "## update without id in body (PUT uses path id)"
curl -sf -X PUT "$B/devices/1" -H "$H" -H 'content-type: application/json' -d '{"name":"smoke-renamed","protocol":"modbus-tcp","config":{"host":"127.0.0.1","port":15020,"unitId":1,"timeoutMs":500},"enabled":true}' | j
curl -sf -X PUT "$B/groups/1" -H "$H" -H 'content-type: application/json' -d '{"deviceId":1,"name":"g-renamed","intervalMs":1000,"timeoutMs":1000,"enabled":true}' | j

echo "## export/import round-trip"
curl -sf "$B/config/export" -H "$H" > "$DIR/export.json"
python3 -c "import json; d=json.load(open('$DIR/export.json'))['data']; print({k: len(v) for k, v in d.items() if isinstance(v, list)})"
curl -sf -X POST "$B/config/import" -H "$H" -H 'content-type: application/json' --data-binary @"$DIR/export.json" | j

echo "## static index served"
curl -s -o /dev/null -w '%{http_code}\n' "http://127.0.0.1:$PORT/"
echo "OK"
