//! Types mirroring the API JSON (camelCase). `Json` is used where the shape is protocol-owned.
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use std::collections::BTreeMap;

pub type JsonMap = serde_json::Map<String, Json>;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Device {
    pub id: i64,
    pub name: String,
    pub protocol: String,
    pub config: Json,
    pub enabled: bool,
    pub status: String,
    pub reason: Option<String>,
    pub group_count: i64,
    pub point_count: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Group {
    pub id: i64,
    pub device_id: i64,
    pub name: String,
    pub interval_ms: i64,
    pub timeout_ms: i64,
    pub enabled: bool,
    pub point_count: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Point {
    pub id: i64,
    pub group_id: i64,
    pub name: String,
    pub address: String,
    pub rw: String,
    pub decode: Json,
    pub unit: Option<String>,
    pub description: Option<String>,
    pub value: Option<Json>,
    pub error: Option<String>,
    pub ts: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct PointCol {
    pub key: String,
    pub label: String,
    pub widget: String,
    #[serde(default)]
    pub form_only: bool,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub options: Vec<(String, String)>,
    #[serde(default)]
    pub default: String,
}

/// `Point.address` composed from several protocol fields (Modbus: 功能码 + 起始寄存器).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct AddressSpec {
    pub separator: String,
    pub label: String,
    pub parts: Vec<PointCol>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Doc {
    pub title: Option<String>,
    pub url: Option<String>,
    pub body_md: Option<String>,
    pub image: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct ProtocolMeta {
    pub name: String,
    pub label: String,
    pub kind: String,
    pub builtin: bool,
    pub device_schema: Json,
    pub decode_schema: Json,
    pub point_columns: Vec<PointCol>,
    pub doc: Doc,
    #[serde(default)]
    pub address: Option<AddressSpec>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Sink {
    pub id: i64,
    pub name: String,
    pub kind: String,
    pub config: Json,
    pub enabled: bool,
    pub group_ids: Vec<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct SinkKind {
    pub kind: String,
    pub label: String,
    pub schema: Json,
    pub doc: Option<Doc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct CenterPlugin {
    pub name: String,
    pub kind: String,
    pub version: String,
    pub label: String,
    pub description: String,
    pub entry: String,
    pub installed: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Plugin {
    pub id: i64,
    pub name: String,
    pub kind: String,
    pub command: String,
    pub manifest: Json,
    pub enabled: bool,
    pub registered: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct AlarmRule {
    pub id: i64,
    pub point_id: i64,
    pub point_name: String,
    pub group_id: i64,
    pub group_name: String,
    pub device_id: i64,
    pub device_name: String,
    pub level: String,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub for_ms: i64,
    pub message: Option<String>,
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Alarm {
    pub id: i64,
    pub rule_id: i64,
    pub point_id: i64,
    pub point_name: String,
    pub group_name: String,
    pub device_name: String,
    pub level: String,
    pub message: String,
    pub value: Option<Json>,
    pub triggered_at: String,
    pub cleared_at: Option<String>,
    pub acked_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Page<T> {
    pub total: i64,
    pub items: Vec<T>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct PointInfo {
    pub id: i64,
    pub name: String,
    pub address: String,
    pub unit: Option<String>,
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Sample {
    pub point_id: i64,
    pub value: Option<Json>,
    pub error: Option<String>,
    pub ts: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Batch {
    pub group_id: i64,
    pub group_name: String,
    pub device_id: i64,
    pub device_name: String,
    pub points: Vec<PointInfo>,
    pub samples: Vec<Sample>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct AlarmEvent {
    pub id: i64,
    pub rule_id: i64,
    pub point_id: i64,
    pub level: String,
    pub message: String,
    pub value: Option<Json>,
    pub triggered_at: String,
    pub cleared: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct SystemInfo {
    pub version: String,
    pub arch: String,
    pub os: String,
    pub uptime_sec: i64,
    pub db_size: i64,
    pub counts: BTreeMap<String, i64>,
    pub protocols: Vec<String>,
    #[serde(default)]
    pub db_path: String,
    #[serde(default)]
    pub port: u16,
    #[serde(default)]
    pub plugin_center_url: String,
    #[serde(default)]
    pub history_cap_per_point: usize,
    #[serde(default)]
    pub alarm_retention_days: i64,
    #[serde(default)]
    pub default_password: bool,
}

/// Display a JSON scalar the way a human expects (`1` not `1.0`, strings bare).
pub fn fmt_json(v: &Json) -> String {
    match v {
        Json::String(s) => s.clone(),
        Json::Null => "—".into(),
        other => other.to_string(),
    }
}
