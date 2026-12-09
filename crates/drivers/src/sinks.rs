//! Northbound sinks: `mqtt` (generic JSON), `xiaozhiyun` (消智云 fire-platform format),
//! `http` (POST JSON), `exec` (plugin process).
//!
//! ```text
//! mqtt        {url, username?, password?, clientId?, topic?:"lotus/{deviceId}/{group}", forwardAlarms?:true, timeoutMs?}
//! xiaozhiyun  {url, username?, password?, clientId?, topicPrefix?:"iottopic", unitType?:192, systemType?:1,
//!              systemAddress?:1, forwardAlarms?:false, timeoutMs?}
//! http        {url, method?:"POST", headers?:{}, forwardAlarms?:true, timeoutMs?}
//! exec        {command, timeoutMs?}
//! ```
use async_trait::async_trait;
use lotus_core::*;
use serde_json::{json, Value as Json};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

#[cfg(feature = "exec")]
use crate::exec::ExecSink;
#[cfg(feature = "mqtt")]
use crate::mqtt;
#[cfg(feature = "http")]
use reqwest::Method;

/// Build a sink from `sink.kind` + `sink.config`. Plugin sinks arrive here as kind `"exec"`
/// with `config.command` already resolved by the engine.
pub async fn build_sink(kind: &str, cfg: &Json) -> Result<Arc<dyn Sink>> {
    match kind {
        #[cfg(feature = "mqtt")]
        "mqtt" => Ok(Arc::new(MqttSink::new(cfg, Payload::Generic).await?)),
        #[cfg(feature = "mqtt")]
        "xiaozhiyun" => Ok(Arc::new(MqttSink::new(cfg, Payload::Xiaozhiyun).await?)),
        #[cfg(feature = "http")]
        "http" => Ok(Arc::new(HttpSink::new(cfg)?)),
        #[cfg(feature = "exec")]
        "exec" => {
            let cmd = cfg
                .get("command")
                .and_then(Json::as_str)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| Error::Config("exec sink 需要 command".into()))?;
            let t = cfg.get("timeoutMs").and_then(Json::as_u64).unwrap_or(5000);
            let params = cfg.get("params").cloned().unwrap_or_else(|| json!({}));
            Ok(Arc::new(ExecSink::new(cmd, t, &params).await?))
        }
        other => Err(Error::msg(format!("未知的转发类型 {other:?}"))),
    }
}

/// Human-readable metadata for the UI's "新增转发应用" form.
pub fn sink_kinds() -> Vec<Json> {
    let mut v = vec![];
    #[cfg(feature = "mqtt")]
    {
        v.push(json!({"kind":"mqtt","label":"MQTT","schema":{
            "type":"object","required":["url"],
            "properties":{
                "url":{"type":"string","title":"Broker 地址","default":"tcp://127.0.0.1:1883"},
                "username":{"type":"string","title":"用户名"},
                "password":{"type":"string","title":"密码","ui:widget":"password"},
                "clientId":{"type":"string","title":"Client ID"},
                "topic":{"type":"string","title":"主题","default":"lotus/{deviceId}/{group}","description":"可用占位符 {deviceId} {device} {groupId} {group}"},
                "forwardAlarms":{"type":"boolean","title":"转发告警","default":true},
                "timeoutMs":{"type":"integer","minimum":500,"default":5000,"title":"超时(ms)"}
            }},"doc":{"bodyMd":"每个采集组每轮采集后推送一条 JSON：`{\"type\":\"batch\",\"ts\":…,\"device\":…,\"group\":…,\"values\":{\"点位名\":值}}`。告警推到 `主题/alarm`。"}}));
        v.push(json!({"kind":"xiaozhiyun","label":"消智云","schema":{
            "type":"object","required":["url"],
            "properties":{
                "url":{"type":"string","title":"Broker 地址"},
                "username":{"type":"string","title":"用户名"},
                "password":{"type":"string","title":"密码","ui:widget":"password"},
                "clientId":{"type":"string","title":"Client ID"},
                "topicPrefix":{"type":"string","title":"主题前缀","default":"iottopic"},
                "unitType":{"type":"integer","title":"部件类型","default":192},
                "systemType":{"type":"integer","title":"系统类型","default":1},
                "systemAddress":{"type":"integer","title":"系统地址","default":1},
                "timeoutMs":{"type":"integer","minimum":500,"default":5000,"title":"超时(ms)"}
            }},"doc":{"title":"消智云","bodyMd":"按消智云 `multi_prop` 格式推送到 `{topicPrefix}/multi_prop/{采集组ID}`。点位名作为 identifier，地址作为 unitAddress，描述作为 unitDiscretion。"}}));
    }
    #[cfg(feature = "http")]
    v.push(json!({"kind":"http","label":"HTTP Webhook","schema":{
        "type":"object","required":["url"],
        "properties":{
            "url":{"type":"string","title":"URL","format":"uri"},
            "method":{"type":"string","enum":["POST","PUT"],"default":"POST","title":"方法"},
            "headers":{"type":"object","title":"请求头","additionalProperties":{"type":"string"}},
            "forwardAlarms":{"type":"boolean","title":"转发告警","default":true},
            "timeoutMs":{"type":"integer","minimum":500,"default":5000,"title":"超时(ms)"}
        }},"doc":{"bodyMd":"每轮采集 POST 一条与 MQTT 相同结构的 JSON。"}}));
    #[cfg(feature = "exec")]
    v.push(json!({"kind":"exec","label":"脚本插件","schema":{
        "type":"object","required":["command"],
        "properties":{
            "command":{"type":"string","title":"命令","description":"每行一个 JSON：启动收 {\"op\":\"open\",\"device\":{params}}，之后收 {\"op\":\"send\",\"event\":…} 回 {\"ok\":true}"},
            "params":{"type":"object","title":"启动参数","description":"键值对，原样作为 open 的 device 传给脚本"},
            "timeoutMs":{"type":"integer","minimum":500,"default":5000,"title":"超时(ms)"}
        }}}));
    v
}

fn s(cfg: &Json, k: &str) -> Option<String> {
    cfg.get(k)
        .and_then(Json::as_str)
        .filter(|v| !v.is_empty())
        .map(String::from)
}

fn b(cfg: &Json, k: &str, default: bool) -> bool {
    cfg.get(k).and_then(Json::as_bool).unwrap_or(default)
}

fn n(cfg: &Json, k: &str, default: u64) -> u64 {
    cfg.get(k).and_then(Json::as_u64).unwrap_or(default)
}

/// `{deviceId}` `{device}` `{groupId}` `{group}` placeholders.
fn render(tpl: &str, b: &Batch) -> String {
    tpl.replace("{deviceId}", &b.device_id.to_string())
        .replace("{device}", &b.device_name)
        .replace("{groupId}", &b.group_id.to_string())
        .replace("{group}", &b.group_name)
}

/// `{"点位名": 值}` + `{"点位名": 错误}` for one batch.
fn values_of(b: &Batch) -> (Json, Json) {
    let mut vals = serde_json::Map::new();
    let mut errs = serde_json::Map::new();
    let names: BTreeMap<i64, &str> = b.points.iter().map(|p| (p.id, p.name.as_str())).collect();
    for s in &b.samples {
        let name = names.get(&s.point_id).copied().unwrap_or("?").to_string();
        match (&s.value, &s.error) {
            (Some(v), _) => {
                vals.insert(name, serde_json::to_value(v).unwrap());
            }
            (_, Some(e)) => {
                errs.insert(name, Json::String(e.clone()));
            }
            _ => {}
        }
    }
    (Json::Object(vals), Json::Object(errs))
}

fn generic_batch(b: &Batch) -> Json {
    let (values, errors) = values_of(b);
    json!({
        "type":"batch",
        "ts": b.samples.first().map(|s| s.ts.to_rfc3339()),
        "deviceId": b.device_id, "device": b.device_name,
        "groupId": b.group_id, "group": b.group_name,
        "values": values, "errors": errors
    })
}

fn xiaozhiyun_batch(b: &Batch, unit_type: u16, system_type: u16, system_address: u16) -> Json {
    let by_id: BTreeMap<i64, &PointInfo> = b.points.iter().map(|p| (p.id, p)).collect();
    let multi: Vec<Json> = b
        .samples
        .iter()
        .filter_map(|s| {
            let p = by_id.get(&s.point_id)?;
            let v = s.value.as_ref()?;
            Some(json!({
                "id": 1,
                "identifier": p.name,
                "value": v,
                "baseMessage": {
                    "unitAddress": p.address,
                    "unitType": unit_type,
                    "systemAddress": system_address,
                    "systemType": system_type,
                    "unitDiscretion": p.description.clone().unwrap_or_default()
                }
            }))
        })
        .collect();
    json!({"id": 1, "multiData": multi})
}

#[derive(Clone, Copy, PartialEq)]
pub enum Payload {
    Generic,
    Xiaozhiyun,
}

#[cfg(feature = "mqtt")]
pub struct MqttSink {
    client: rumqttc::AsyncClient,
    payload: Payload,
    topic: String,
    prefix: String,
    forward_alarms: bool,
    unit_type: u16,
    system_type: u16,
    system_address: u16,
    timeout: Duration,
    _handle: tokio::task::JoinHandle<()>,
}

#[cfg(feature = "mqtt")]
impl MqttSink {
    pub async fn new(cfg: &Json, payload: Payload) -> Result<Self> {
        let url = s(cfg, "url").ok_or_else(|| Error::Config("mqtt sink 需要 url".into()))?;
        let client_id =
            s(cfg, "clientId").unwrap_or_else(|| format!("lotus-sink-{}", std::process::id()));
        let (client, ev) = mqtt::connect(
            &url,
            s(cfg, "username").as_deref(),
            s(cfg, "password").as_deref(),
            &client_id,
        )
        .await?;
        let handle = mqtt::spawn_event_loop(ev, |_, _| {});
        Ok(Self {
            client,
            payload,
            topic: s(cfg, "topic").unwrap_or_else(|| "lotus/{deviceId}/{group}".into()),
            prefix: s(cfg, "topicPrefix").unwrap_or_else(|| "iottopic".into()),
            forward_alarms: b(cfg, "forwardAlarms", payload == Payload::Generic),
            unit_type: n(cfg, "unitType", 192) as u16,
            system_type: n(cfg, "systemType", 1) as u16,
            system_address: n(cfg, "systemAddress", 1) as u16,
            timeout: Duration::from_millis(n(cfg, "timeoutMs", 5000)),
            _handle: handle,
        })
    }

    async fn publish(&self, topic: &str, body: Json) -> Result<()> {
        let bytes = serde_json::to_vec(&body)?;
        tokio::time::timeout(
            self.timeout,
            self.client
                .publish(topic, rumqttc::QoS::AtLeastOnce, false, bytes),
        )
        .await
        .map_err(|_| Error::Timeout(self.timeout.as_millis() as u64))?
        .map_err(|e| Error::msg(format!("publish {topic} 失败: {e}")))
    }
}

#[cfg(feature = "mqtt")]
#[async_trait]
impl Sink for MqttSink {
    async fn send(&self, ev: &SinkEvent) -> Result<()> {
        match ev {
            SinkEvent::Batch(b) => match self.payload {
                Payload::Generic => {
                    let topic = render(&self.topic, b);
                    self.publish(&topic, generic_batch(b)).await
                }
                Payload::Xiaozhiyun => {
                    let topic = format!("{}/multi_prop/{}", self.prefix, b.group_id);
                    self.publish(
                        &topic,
                        xiaozhiyun_batch(b, self.unit_type, self.system_type, self.system_address),
                    )
                    .await
                }
            },
            SinkEvent::Alarm(a) if self.forward_alarms => {
                let topic = format!("{}/alarm", self.prefix);
                self.publish(
                    &topic,
                    json!({"type":"alarm","ts": a.triggered_at.to_rfc3339(),"alarm": a}),
                )
                .await
            }
            SinkEvent::Alarm(_) => Ok(()),
        }
    }
}

#[cfg(feature = "http")]
pub struct HttpSink {
    url: String,
    method: Method,
    headers: Vec<(String, String)>,
    forward_alarms: bool,
    timeout: Duration,
    client: reqwest::Client,
}

#[cfg(feature = "http")]
impl HttpSink {
    pub fn new(cfg: &Json) -> Result<Self> {
        let url = s(cfg, "url").ok_or_else(|| Error::Config("http sink 需要 url".into()))?;
        let method = s(cfg, "method").unwrap_or_else(|| "POST".into());
        let method = Method::from_bytes(method.as_bytes())
            .map_err(|_| Error::Config(format!("方法 {method:?} 非法")))?;
        let headers = match cfg.get("headers") {
            Some(Json::Object(m)) => m
                .iter()
                .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                .collect(),
            _ => vec![],
        };
        let timeout = Duration::from_millis(n(cfg, "timeoutMs", 5000));
        Ok(Self {
            url,
            method,
            headers,
            forward_alarms: b(cfg, "forwardAlarms", true),
            timeout,
            client: reqwest::Client::new(),
        })
    }
}

#[cfg(feature = "http")]
#[async_trait]
impl Sink for HttpSink {
    async fn send(&self, ev: &SinkEvent) -> Result<()> {
        let body = match ev {
            SinkEvent::Batch(b) => generic_batch(b),
            SinkEvent::Alarm(a) if self.forward_alarms => {
                json!({"type":"alarm","ts": a.triggered_at.to_rfc3339(),"alarm": a})
            }
            SinkEvent::Alarm(_) => return Ok(()),
        };
        let mut req = self
            .client
            .request(self.method.clone(), &self.url)
            .timeout(self.timeout)
            .json(&body);
        for (k, v) in &self.headers {
            req = req.header(k, v);
        }
        let resp = req
            .send()
            .await
            .map_err(|e| Error::msg(format!("HTTP 推送失败: {e}")))?;
        if !resp.status().is_success() {
            return Err(Error::msg(format!("HTTP 推送返回 {}", resp.status())));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;

    fn batch() -> Batch {
        Batch {
            group_id: 5,
            group_name: "g1".into(),
            device_id: 2,
            device_name: "电表A".into(),
            points: vec![
                PointInfo {
                    id: 7,
                    name: "电压".into(),
                    address: "3!100".into(),
                    unit: Some("V".into()),
                    description: Some("A相".into()),
                },
                PointInfo {
                    id: 8,
                    name: "电流".into(),
                    address: "3!101".into(),
                    unit: None,
                    description: None,
                },
            ],
            samples: vec![
                Sample::ok(7, Value::Float(220.5)),
                Sample::err(8, "timeout"),
            ],
        }
    }

    #[test]
    fn generic_payload() {
        let j = generic_batch(&batch());
        assert_eq!(j["values"]["电压"], json!(220.5));
        assert_eq!(j["errors"]["电流"], "timeout");
        assert_eq!(render("lotus/{deviceId}/{group}", &batch()), "lotus/2/g1");
    }

    #[test]
    fn xiaozhiyun_payload() {
        let j = xiaozhiyun_batch(&batch(), 192, 1, 1);
        assert_eq!(
            j["multiData"].as_array().unwrap().len(),
            1,
            "errored samples are not sent"
        );
        assert_eq!(j["multiData"][0]["identifier"], "电压");
        assert_eq!(j["multiData"][0]["baseMessage"]["unitAddress"], "3!100");
        assert_eq!(j["multiData"][0]["baseMessage"]["unitDiscretion"], "A相");
    }

    #[test]
    #[allow(dead_code)]
    fn alarm_event_shape() {
        let a = AlarmEvent {
            id: 1,
            rule_id: 1,
            point_id: 7,
            level: "warning".into(),
            message: "m".into(),
            value: Some(Value::Int(1)),
            triggered_at: Utc::now(),
            cleared: false,
        };
        let j = serde_json::to_value(SinkEvent::Alarm(a)).unwrap();
        assert_eq!(j["type"], "alarm");
    }
}
