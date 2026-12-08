#!/usr/bin/env python3
"""示例北向插件（sink）：把收到的每条 batch / alarm 打到 stderr（日志）。演示 kind=sink。

安装为北向插件后，在「向北应用 → 新增」选「脚本插件」或引用本插件。
"""
import os
import sys

here = os.path.dirname(os.path.abspath(__file__))
sys.path[:0] = [here, os.path.join(here, "..")]
from lotus_plugin import Plugin, run  # noqa: E402


class Logger(Plugin):
    label = "日志输出（示例）"
    kind = "sink"
    version = "1.0.0"
    device_schema = {"type": "object", "properties": {}}

    def open(self, device):
        pass

    def on_send(self, event):
        print(event, file=sys.stderr, flush=True)


if __name__ == "__main__":
    run(Logger)
