//! Raspberry Pi GPIO southbound driver (Linux + `--features gpio`).
//!
//! ```text
//! device.config  {}                       (the Pi itself)
//! point.address  BCM pin number, e.g. "17"
//! point.decode   {dir:"in"|"out", pull:"up"|"down"|"none", edge:"both"|"rising"|"falling"}
//! ```
use async_trait::async_trait;
use lotus_core::*;
use serde_json::{json, Value as Json};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;

pub struct GpioProtocol {
    meta: ProtocolMeta,
}

impl GpioProtocol {
    pub fn new() -> Self {
        Self {
            meta: ProtocolMeta {
                name: "gpio".into(),
                label: "树莓派 GPIO".into(),
                kind: Kind::Both,
                builtin: true,
                device_schema: json!({"type":"object","properties":{}}),
                decode_schema: json!({
                    "type":"object",
                    "properties":{
                        "dir":{"type":"string","enum":["in","out"],"default":"in","title":"方向"},
                        "pull":{"type":"string","enum":["none","up","down"],"default":"up","title":"上下拉"},
                        "edge":{"type":"string","enum":["both","rising","falling"],"default":"both","title":"中断触发"}
                    }
                }),
                point_columns: vec![
                    PointCol { key: "address".into(), label: "BCM 引脚".into(), widget: "number".into(), ..Default::default() },
                    PointCol { key: "decode.dir".into(), label: "方向".into(), widget: "select".into(), ..Default::default() },
                    PointCol { key: "decode.pull".into(), label: "上下拉".into(), widget: "select".into(), ..Default::default() },
                ],
                doc: Doc {
                    title: Some("GPIO 点位".into()),
                    body_md: Some("地址填 BCM 编号（不是物理针脚号）。输入引脚按「中断触发」推送变化值；可写引脚设为 `out` 后下发 true/false。".into()),
                    ..Default::default()
                },
                address: None,
            },
        }
    }
}

impl Default for GpioProtocol {
    fn default() -> Self {
        Self::new()
    }
}

fn pin_of(p: &Point) -> Result<u8> {
    p.address
        .trim()
        .parse()
        .map_err(|_| Error::msg(format!("引脚 {:?} 非法", p.address)))
}

fn str(d: &Json, k: &str, default: &str) -> String {
    d.get(k)
        .and_then(Json::as_str)
        .unwrap_or(default)
        .to_string()
}

fn to_err(e: rppal::gpio::Error) -> Error {
    Error::msg(e.to_string())
}

pub struct GpioSession {
    gpio: Arc<rppal::gpio::Gpio>,
}

#[async_trait]
impl Session for GpioSession {
    fn supports_subscribe(&self) -> bool {
        true
    }

    async fn read(&self, points: &[Point]) -> Vec<Sample> {
        points
            .iter()
            .map(|p| {
                pin_of(p)
                    .and_then(|n| self.gpio.get(n).map_err(to_err))
                    .map(|pin| Sample::ok(p.id, Value::Bool(pin.is_high())))
                    .unwrap_or_else(|e| Sample::err(p.id, e.to_string()))
            })
            .collect()
    }

    async fn write(&self, point: &Point, value: Value) -> Result<Value> {
        if !point.rw.write() {
            return Err(Error::msg("点位为只读"));
        }
        let mut pin = self.gpio.get(pin_of(point)?).map_err(to_err)?.into_output();
        pin.write(match value {
            Value::Bool(b) => b,
            Value::Int(i) => i != 0,
            Value::Float(f) => f != 0.0,
            Value::Text(s) => matches!(s.trim(), "1" | "true" | "on" | "high"),
        });
        Ok(value)
    }

    async fn subscribe(&self, points: &[Point], tx: mpsc::Sender<Sample>) -> Result<()> {
        use rppal::gpio::{Edge, Trigger};
        for p in points {
            let n = pin_of(p)?;
            let edge = match str(&p.decode, "edge", "both").as_str() {
                "rising" => Edge::Rising,
                "falling" => Edge::Falling,
                _ => Edge::Both,
            };
            let trigger = match str(&p.decode, "pull", "up").as_str() {
                "down" => Trigger::FallingEdge,
                _ => Trigger::BothEdges,
            };
            let _ = trigger;
            let mut pin = match str(&p.decode, "pull", "up").as_str() {
                "down" => self.gpio.get(n).map_err(to_err)?.into_input_pulldown(),
                "none" => self.gpio.get(n).map_err(to_err)?.into_input(),
                _ => self.gpio.get(n).map_err(to_err)?.into_input_pullup(),
            };
            pin.set_interrupt(edge).map_err(to_err)?;
            let tx = tx.clone();
            tokio::task::spawn_blocking(move || loop {
                match pin.poll_interrupt(true, Some(Duration::from_secs(5))) {
                    Ok(Some(level)) => {
                        if tx
                            .blocking_send(Sample::ok(
                                p.id,
                                Value::Bool(level == rppal::gpio::Level::High),
                            ))
                            .is_err()
                        {
                            break;
                        }
                    }
                    Ok(None) => {}
                    Err(e) => {
                        tracing::warn!("gpio poll pin {n}: {e}");
                        break;
                    }
                }
            });
        }
        Ok(())
    }

    async fn ping(&self) -> Result<()> {
        Ok(())
    }
}

#[async_trait]
impl Protocol for GpioProtocol {
    fn meta(&self) -> &ProtocolMeta {
        &self.meta
    }

    async fn open(&self, dev: &Device) -> Result<Arc<dyn Session>> {
        let gpio = rppal::gpio::Gpio::new().map_err(to_err)?;
        tracing::info!(device = %dev.name, "gpio ready");
        Ok(Arc::new(GpioSession {
            gpio: Arc::new(gpio),
        }))
    }
}
