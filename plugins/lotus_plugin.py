"""LotusBridge 插件辅助库 —— 处理 JSON-lines 协议，作者只需实现 read() / write() / subscribe()。

协议（每行一个 JSON 对象，stdin 进 stdout 出）：
  ← {"op":"describe"}                 → {"label","kind":"poll|push|both","version","deviceSchema","decodeSchema","pointColumns","doc"}
  ← {"op":"open","device":{...}}      → {"ok":true} | {"error":"…"}   （转发插件：device = 应用里填的「插件参数」，校验失败返回 error）
  ← {"op":"read","points":[{id,address,decode}]}   → 每个点位一行 {"point":id,"value":v} 或 {"point":id,"error":"…"}
  ← {"op":"write","point":{…},"value":v}           → {"point":id,"value":v} | {"error":"…"}
  ← {"op":"subscribe","points":[…]}  (push)        → 有数据就推 {"point":id,"value":v}
  ← {"op":"send","event":{…}}        (转发插件)    → {"ok":true} | {"error":"…"}

示例：
    import sys, os; sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))
    from lotus_plugin import Plugin, run

    class Mine(Plugin):
        label = "我的协议"; kind = "poll"; version = "1.0.0"
        device_schema = {"type": "object", "properties": {"host": {"type": "string", "title": "地址"}}}
        def open(self, device): self.cfg = device.get("config", {})
        def read(self, points): return {p["id"]: 1.23 for p in points}   # 或 {id: Exception("失败原因")}

    run(Mine)
"""
import json
import sys
from datetime import datetime


class Plugin:
    label = "插件"
    kind = "poll"          # poll: 引擎定时调 read；push: 调 subscribe 后由插件主动 emit；both: 两者都支持
    version = "0.1.0"
    device_schema = {"type": "object", "properties": {}}
    decode_schema = {"type": "object", "properties": {}}
    point_columns = [{"key": "address", "label": "标识", "widget": "input"}]
    doc = {}               # {"title","url","bodyMd","image"} 可选

    def log(self, msg):
        """写一行到 stderr：网关日志里带插件名，页面上该插件的「日志」弹窗也能看到。"""
        print(f"{datetime.now():%H:%M:%S} {msg}", file=sys.stderr, flush=True)

    def open(self, device):
        """device = {"id","name","config"}；失败请 raise。"""

    def read(self, points):
        """返回 {point_id: value 或 Exception}。"""
        raise NotImplementedError

    def write(self, point, value):
        raise NotImplementedError("只读")

    def subscribe(self, points, emit):
        """push 模式：阻塞循环，有数据就 emit(point_id, value)。"""
        raise NotImplementedError("不支持推送")

    def on_send(self, event):
        """转发插件：event = {"type":"batch"|"alarm", ...}。"""


def describe(p):
    return {
        "label": p.label, "kind": p.kind, "version": p.version,
        "deviceSchema": p.device_schema, "decodeSchema": p.decode_schema,
        "pointColumns": p.point_columns, "doc": p.doc,
    }


def run(cls):
    p = cls()
    out = sys.stdout

    def send(obj):
        out.write(json.dumps(obj, ensure_ascii=False, default=str) + "\n")
        out.flush()

    def err(e):
        return str(e) or e.__class__.__name__

    for line in sys.stdin:
        line = line.strip()
        if not line:
            continue
        try:
            req = json.loads(line)
        except Exception:
            continue
        op = req.get("op")
        if op == "describe":
            send(describe(p))
        elif op == "open":
            try:
                p.open(req.get("device", {}))
                send({"ok": True})
            except Exception as e:
                send({"error": err(e)})
        elif op == "read":
            points = req.get("points", [])
            try:
                res = p.read(points)
                for pt in points:
                    v = res.get(pt["id"]) if isinstance(res, dict) else None
                    if isinstance(v, Exception):
                        send({"point": pt["id"], "error": err(v)})
                    else:
                        send({"point": pt["id"], "value": v})
            except Exception as e:
                for pt in points:
                    send({"point": pt["id"], "error": err(e)})
        elif op == "write":
            try:
                v = p.write(req["point"], req.get("value"))
                send({"point": req["point"]["id"], "value": v})
            except Exception as e:
                send({"error": err(e)})
        elif op == "subscribe":
            try:
                p.subscribe(req.get("points", []), lambda pid, v: send({"point": pid, "value": v}))
            except Exception as e:
                send({"error": err(e)})
        elif op == "send":
            try:
                p.on_send(req.get("event", {}))
                send({"ok": True})
            except Exception as e:
                send({"error": err(e)})


if __name__ == "__main__":
    # `python3 lotus_plugin.py describe` 自检
    run(Plugin)
