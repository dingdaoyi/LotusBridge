#!/usr/bin/env python3
"""示例协议（push）：CPU 温度，按间隔主动推送。演示 kind=push 的 subscribe 模式。

设备配置：{"intervalMs": 1000}
"""
import os
import random
import sys
import time

here = os.path.dirname(os.path.abspath(__file__))
sys.path[:0] = [here, os.path.join(here, "..")]
from lotus_plugin import Plugin, run  # noqa: E402


def read_temp():
    for path in ("/sys/class/thermal/thermal_zone0/temp", "/sys/class/hwmon/hwmon0/temp1_input"):
        try:
            return round(int(open(path).read().strip()) / 1000, 1)
        except Exception:
            continue
    return round(random.uniform(40, 60), 1)  # 非嵌入式主机：回退为模拟值


class CpuTemp(Plugin):
    label = "CPU 温度（示例）"
    kind = "both"
    version = "1.0.0"
    device_schema = {
        "type": "object",
        "properties": {"intervalMs": {"type": "integer", "minimum": 200, "default": 1000, "title": "采集间隔(ms)"}},
    }
    point_columns = [{"key": "address", "label": "标识", "widget": "input"}]

    def open(self, device):
        self.interval = device.get("config", {}).get("intervalMs", 1000) / 1000

    def read(self, points):
        v = read_temp()
        return {p["id"]: v for p in points}

    def subscribe(self, points, emit):
        while True:
            v = read_temp()
            for p in points:
                emit(p["id"], v)
            time.sleep(self.interval)


if __name__ == "__main__":
    run(CpuTemp)
