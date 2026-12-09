//! LotusBridge core: protocol-agnostic domain types, the `Protocol` / `Session` / `Sink`
//! traits and shared decode helpers. No I/O happens here — drivers do I/O, the engine runs them.
pub mod decode;
pub mod schema;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use std::sync::Arc;
use tokio::sync::mpsc;

pub use decode::{
    apply_number, coerce, json_path, num_round, value_to_words, word_count, words_to_value,
};
pub use schema::validate;

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Msg(String),
    #[error("unsupported: {0}")]
    Unsupported(&'static str),
    #[error("timeout after {0} ms")]
    Timeout(u64),
    #[error("invalid config: {0}")]
    Config(String),
}

impl Error {
    pub fn msg(s: impl Into<String>) -> Self {
        Error::Msg(s.into())
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Msg(e.to_string())
    }
}

impl From<serde_json::Error> for Error {
    fn from(e: serde_json::Error) -> Self {
        Error::Msg(e.to_string())
    }
}

/// A point value. Serializes as a bare JSON scalar (untagged).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Value {
    Bool(bool),
    Int(i64),
    Float(f64),
    Text(String),
}

impl Value {
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Value::Int(i) => Some(*i as f64),
            Value::Float(f) => Some(*f),
            _ => None,
        }
    }
    pub fn type_name(&self) -> &'static str {
        match self {
            Value::Bool(_) => "bool",
            Value::Int(_) => "int",
            Value::Float(_) => "float",
            Value::Text(_) => "string",
        }
    }
    pub fn from_json(j: Json) -> Option<Value> {
        match j {
            Json::Bool(b) => Some(Value::Bool(b)),
            Json::Number(n) => n
                .as_i64()
                .map(Value::Int)
                .or_else(|| n.as_f64().map(Value::Float)),
            Json::String(s) => Some(Value::Text(s)),
            _ => None,
        }
    }
}

impl std::fmt::Display for Value {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Value::Bool(b) => write!(f, "{b}"),
            Value::Int(i) => write!(f, "{i}"),
            Value::Float(x) => write!(f, "{x}"),
            Value::Text(s) => f.write_str(s),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Rw {
    #[default]
    R,
    W,
    Rw,
}

impl Rw {
    pub fn read(self) -> bool {
        matches!(self, Rw::R | Rw::Rw)
    }
    pub fn write(self) -> bool {
        matches!(self, Rw::W | Rw::Rw)
    }
}

/// One physical device / slave / broker connection. `config` is interpreted by the protocol.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Device {
    #[serde(default)]
    pub id: i64,
    pub name: String,
    pub protocol: String,
    pub config: Json,
    pub enabled: bool,
}

/// A set of points on one device polled at the same interval.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Group {
    #[serde(default)]
    pub id: i64,
    pub device_id: i64,
    pub name: String,
    pub interval_ms: i64,
    pub timeout_ms: i64,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Point {
    pub id: i64,
    pub group_id: i64,
    pub name: String,
    /// Protocol-native address: Modbus `"3!100"`, MQTT topic, GPIO pin `"17"`.
    pub address: String,
    pub rw: Rw,
    /// Protocol-owned decoding rules, validated against `ProtocolMeta::decode_schema`.
    pub decode: Json,
    pub unit: Option<String>,
    pub description: Option<String>,
}

/// One reading. `value` and `error` are mutually exclusive.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Sample {
    pub point_id: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub ts: DateTime<Utc>,
}

impl Sample {
    pub fn ok(point_id: i64, value: Value) -> Self {
        Sample {
            point_id,
            value: Some(value),
            error: None,
            ts: Utc::now(),
        }
    }
    pub fn err(point_id: i64, msg: impl Into<String>) -> Self {
        Sample {
            point_id,
            value: None,
            error: Some(msg.into()),
            ts: Utc::now(),
        }
    }
    pub fn is_ok(&self) -> bool {
        self.value.is_some()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// Only `Session::read` works; the engine polls.
    Poll,
    /// Only `Session::subscribe` works; the driver pushes.
    Push,
    Both,
    /// Northbound plugin: never registered as a protocol, only referenced by a `sink` row.
    Sink,
}

/// One column of the point table on the UI. `key` is a dotted path into `Point`
/// (`address`, `decode.type`); `widget` is `input` | `number` | `select`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PointCol {
    /// Dotted path into `Point`, e.g. `address`, `unit`, `decode.scale`.
    pub key: String,
    pub label: String,
    pub widget: String,
    /// Shown in the add/edit form only (kept out of the table): type-specific extras like word order.
    #[serde(default)]
    pub form_only: bool,
    /// Input hint for the form.
    #[serde(default)]
    pub description: String,
    /// `(value, label)` choices for `widget: select` columns that have no decode-schema enum.
    #[serde(default)]
    pub options: Vec<(String, String)>,
    /// Initial value for columns that are not backed by the decode schema (address parts).
    #[serde(default)]
    pub default: String,
}

/// A point address written as several protocol fields instead of one opaque string, so the form
/// shows what an instrument manual shows. Modbus: `功能码` + `起始寄存器`, joined `3!100`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddressSpec {
    pub separator: String,
    /// Column label of the composed address in the point table.
    pub label: String,
    /// One entry per address segment, in order.
    pub parts: Vec<PointCol>,
}

/// "插件说明" panel content. All optional; empty doc hides the panel.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Doc {
    pub title: Option<String>,
    pub url: Option<String>,
    pub body_md: Option<String>,
    pub image: Option<String>,
}

/// Everything the UI and the engine need to know about a protocol without instantiating it.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProtocolMeta {
    /// `Device.protocol` references this.
    pub name: String,
    pub label: String,
    pub kind: Kind,
    pub builtin: bool,
    /// JSON Schema for `Device.config`.
    pub device_schema: Json,
    /// JSON Schema for `Point.decode`.
    pub decode_schema: Json,
    pub point_columns: Vec<PointCol>,
    pub doc: Doc,
    /// Present when `Point.address` is composed from several fields (see `AddressSpec`).
    #[serde(default)]
    pub address: Option<AddressSpec>,
}

/// A southbound driver. One instance per protocol; `open` yields a per-device `Session`.
#[async_trait]
pub trait Protocol: Send + Sync {
    fn meta(&self) -> &ProtocolMeta;
    async fn open(&self, dev: &Device) -> Result<Arc<dyn Session>>;
}

/// A live connection to one device.
#[async_trait]
pub trait Session: Send + Sync {
    fn supports_subscribe(&self) -> bool {
        false
    }
    /// Batch read. The driver should coalesce requests (e.g. contiguous Modbus registers).
    /// Returns one `Sample` per point, in order; a failure on one chunk must not drop the others.
    async fn read(&self, points: &[Point]) -> Vec<Sample>;
    async fn write(&self, point: &Point, value: Value) -> Result<Value>;
    /// Push-mode protocols (MQTT, GPIO interrupts, streaming scripts) implement this.
    async fn subscribe(&self, _points: &[Point], _tx: mpsc::Sender<Sample>) -> Result<()> {
        Err(Error::Unsupported("subscribe"))
    }
    /// Liveness probe; `Err` makes the engine reopen the session.
    async fn ping(&self) -> Result<()>;
}

/// Point metadata a sink needs to render a batch (names, not just ids).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PointInfo {
    pub id: i64,
    pub name: String,
    pub address: String,
    pub unit: Option<String>,
    pub description: Option<String>,
}

impl From<&Point> for PointInfo {
    fn from(p: &Point) -> Self {
        PointInfo {
            id: p.id,
            name: p.name.clone(),
            address: p.address.clone(),
            unit: p.unit.clone(),
            description: p.description.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Batch {
    pub group_id: i64,
    pub group_name: String,
    pub device_id: i64,
    pub device_name: String,
    pub points: Vec<PointInfo>,
    pub samples: Vec<Sample>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AlarmEvent {
    pub id: i64,
    pub rule_id: i64,
    pub point_id: i64,
    pub level: String,
    pub message: String,
    pub value: Option<Value>,
    pub triggered_at: DateTime<Utc>,
    pub cleared: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum SinkEvent {
    Batch(Batch),
    Alarm(AlarmEvent),
}

/// The parameters a north app configured as `kind: plugin` passes to its plugin: everything in the
/// sink config except the wiring keys (`pluginId`, `timeoutMs`). Validated against the plugin's
/// `deviceSchema` and handed to the plugin as the `open` payload.
pub fn sink_params(sink_config: &serde_json::Value) -> serde_json::Value {
    let m = sink_config
        .as_object()
        .map(|o| {
            o.iter()
                .filter(|(k, _)| k.as_str() != "pluginId" && k.as_str() != "timeoutMs")
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect::<serde_json::Map<String, serde_json::Value>>()
        })
        .unwrap_or_default();
    serde_json::Value::Object(m)
}

/// A northbound destination. One instance per `sink` row; rebuilt when its config changes.
#[async_trait]
pub trait Sink: Send + Sync {
    async fn send(&self, ev: &SinkEvent) -> Result<()>;
    async fn close(&self) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn value_serializes_as_scalar() {
        assert_eq!(serde_json::to_string(&Value::Float(1.5)).unwrap(), "1.5");
        assert_eq!(serde_json::to_string(&Value::Bool(true)).unwrap(), "true");
        assert_eq!(serde_json::to_string(&Value::Int(7)).unwrap(), "7");
    }

    #[test]
    fn sample_json_shape() {
        let s = Sample::err(1, "timeout");
        let j = serde_json::to_value(&s).unwrap();
        assert_eq!(j["pointId"], 1);
        assert_eq!(j["error"], "timeout");
        assert!(j.get("value").is_none());
    }

    #[test]
    fn rw_flags() {
        assert!(Rw::R.read() && !Rw::R.write());
        assert!(Rw::Rw.read() && Rw::Rw.write());
        assert!(!Rw::W.read() && Rw::W.write());
        assert_eq!(serde_json::to_string(&Rw::Rw).unwrap(), "\"rw\"");
    }
}
