#!/usr/bin/env python3
"""北向插件示例：把收到的每条采集批次 / 告警追加写到脚本同目录的 logger-sink.log，一行一个 JSON。

安装后到「向北应用 → 新增 → 已安装的北向插件」选用，绑定采集组，每轮采集写一行。
"""
import json
import os
import sys

here = os.path.dirname(os.path.abspath(__file__))
sys.path[:0] = [here, os.path.join(here, "..")]
from lotus_plugin import Plugin, run  # noqa: E402

LOG = os.path.join(here, "logger-sink.log")


class Logger(Plugin):
    label = "日志输出（北向示例）"
    kind = "sink"
    version = "1.0.0"
    device_schema = {"type": "object", "properties": {}}
    doc = {
        "title": "日志输出（北向示例）",
        "bodyMd": "把每条采集批次 / 告警追加写到脚本同目录的 `logger-sink.log`（一行一个 JSON），同时打到网关日志。用于走通 安装 → 新建北向应用 → 绑定采集组 → 看输出 全流程。",
    }

    def on_send(self, event):
        line = json.dumps(event, ensure_ascii=False, default=str)
        print(line, file=sys.stderr, flush=True)
        with open(LOG, "a", encoding="utf-8") as f:
            f.write(line + "\n")


if __name__ == "__main__":
    run(Logger)
