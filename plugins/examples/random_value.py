#!/usr/bin/env python3
"""示例协议（poll）：每个点位返回一个区间内的随机数。用于走通「安装插件 → 新增设备接入 → 出值」全流程。

设备配置：{"min": 0, "max": 100}
点位地址：任意字符串
"""
import os
import random
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from lotus_plugin import Plugin, run  # noqa: E402


class Random(Plugin):
    label = "随机数（示例）"
    kind = "poll"
    version = "1.0.0"
    device_schema = {
        "type": "object",
        "properties": {
            "min": {"type": "number", "default": 0, "title": "最小值"},
            "max": {"type": "number", "default": 100, "title": "最大值"},
        },
    }
    point_columns = [{"key": "address", "label": "标识", "widget": "input"}, {"key": "unit", "label": "单位", "widget": "input"}]
    doc = {"title": "随机数示例", "bodyMd": "纯演示用：每个点位返回 `[min, max)` 内的随机数。安装后到「设备接入 → 新增」选择本协议即可。"}

    def open(self, device):
        cfg = device.get("config", {})
        self.lo, self.hi = float(cfg.get("min", 0)), float(cfg.get("max", 100))

    def read(self, points):
        return {p["id"]: round(random.uniform(self.lo, self.hi), 2) for p in points}

    def write(self, point, value):
        return value


if __name__ == "__main__":
    run(Random)
