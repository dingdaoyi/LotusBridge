//! MQTT southbound driver (push).
//!
//! ```text
//! device.config {url:"tcp://host:1883", username?, password?, clientId?, timeoutMs?=5000}
//! point.address  topic filter to subscribe: "plant/1/temp", "plant/+/temp", "plant/#"
//! point.decode   {path:"data.temp", type:"number"|"boolean"|"string"|"auto", writeTopic?}
//! ```
//! Every incoming publish is matched against each point's filter, extracted with `path`,
//! coerced with `type` and pushed to the engine. `read` returns the last known value.
use async_trait::async_trait;
use lotus_core::*;
use serde::Deserialize;
use serde_json::{json, Value as Json};
use std::collections::HashMap;
use std::sync::{Arc, RwLock};
use std::time::Duration;
use tokio::sync::{mpsc, Mutex};
use tokio::task::JoinHandle;

/// Broker URL → (host, port). Only plain `tcp://` (and its aliases) in this version.
pub fn parse_url(url: &str) -> Result<(String, u16)> {
    let (scheme, rest) = url
        .split_once("://")
        .ok_or_else(|| Error::Config(format!("url {url:?} 应为 tcp://host:port")))?;
    match scheme {
        "tcp" | "mqtt" => {}
        "ssl" | "tls" | "mqtts" | "ws" | "wss" => {
            return Err(Error::Config(format!("{scheme}:// 暂不支持，请用 tcp://")))
        }
        other => return Err(Error::Config(format!("未知 scheme {other:?}"))),
    }
    let (host, port) = match rest.rsplit_once(':') {
        Some((h, p)) => (
            h.to_string(),
            p.parse()
                .map_err(|_| Error::Config(format!("端口 {p:?} 非法")))?,
        ),
        None => (rest.to_string(), 1883),
    };
    Ok((host, port))
}

pub async fn connect(
    url: &str,
    username: Option<&str>,
    password: Option<&str>,
    client_id: &str,
) -> Result<(rumqttc::AsyncClient, rumqttc::EventLoop)> {
    let (host, port) = parse_url(url)?;
    let mut opts = rumqttc::MqttOptions::new(client_id, host, port);
    opts.set_keep_alive(Duration::from_secs(30));
    opts.set_clean_session(true);
    if let Some(u) = username {
        opts.set_credentials(u.to_string(), password.unwrap_or("").to_string());
    }
    // rumqttc connects lazily on the first `poll()`; connection errors surface in the event loop
    let (client, ev) = rumqttc::AsyncClient::new(opts, 64);
    Ok((client, ev))
}

/// Drive the event loop forever; every incoming publish goes to `on_publish`.
/// Connection errors are logged and retried — rumqttc reconnects inside `poll()`.
pub fn spawn_event_loop(
    mut ev: rumqttc::EventLoop,
    on_publish: impl Fn(String, Vec<u8>) + Send + Sync + 'static,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            match ev.poll().await {
                Ok(rumqttc::Event::Incoming(rumqttc::Packet::Publish(p))) => {
                    on_publish(p.topic.to_string(), p.payload.to_vec())
                }
                Ok(_) => {}
                Err(e) => {
                    tracing::warn!("mqtt event loop: {e}; retrying in 2s");
                    tokio::time::sleep(Duration::from_secs(2)).await;
                }
            }
        }
    })
}

/// MQTT topic filter matching with `+` (one level) and `#` (rest of tree).
pub fn topic_matches(filter: &str, topic: &str) -> bool {
    let f: Vec<&str> = filter.split('/').collect();
    let t: Vec<&str> = topic.split('/').collect();
    for (i, seg) in f.iter().enumerate() {
        if *seg == "#" {
            return true;
        }
        if i >= t.len() {
            return false;
        }
        if *seg != "+" && *seg != t[i] {
            return false;
        }
    }
    f.len() == t.len()
}

fn schema() -> Json {
    json!({
        "type":"object",
        "required":["url"],
        "properties":{
            "url":{"type":"string","title":"Broker 地址","default":"tcp://127.0.0.1:1883"},
            "username":{"type":"string","title":"用户名"},
            "password":{"type":"string","title":"密码","ui:widget":"password"},
            "clientId":{"type":"string","title":"Client ID","description":"留空自动生成"},
            "timeoutMs":{"type":"integer","minimum":500,"default":5000,"title":"超时(ms)"}
        }
    })
}

pub struct MqttProtocol {
    meta: ProtocolMeta,
}

impl MqttProtocol {
    pub fn new() -> Self {
        Self {
            meta: ProtocolMeta {
                name: "mqtt".into(),
                label: "MQTT".into(),
                kind: Kind::Both,
                builtin: true,
                device_schema: schema(),
                decode_schema: json!({
                    "type":"object",
                    "properties":{
                        "path":{"type":"string","title":"JSON 路径","description":"如 data.temp；留根取整个载荷"},
                        "type":{"type":"string","enum":["auto","number","boolean","string"],"default":"auto","title":"类型"},
                        "writeTopic":{"type":"string","title":"下发主题","description":"留空则为 订阅主题/set"}
                    }
                }),
                point_columns: vec![
                    PointCol { key: "address".into(), label: "订阅主题".into(), widget: "input".into(), ..Default::default() },
                    PointCol { key: "decode.path".into(), label: "JSON 路径".into(), widget: "input".into(), ..Default::default() },
                    PointCol { key: "decode.type".into(), label: "类型".into(), widget: "select".into(), ..Default::default() },
                    PointCol { key: "unit".into(), label: "单位".into(), widget: "input".into(), ..Default::default() },
                ],
                doc: Doc {
                    title: Some("MQTT 点位".into()),
                    body_md: Some(
                        "每个点位订阅一个主题（支持 `+` 和 `#` 通配）。载荷按 JSON 解析，用「JSON 路径」取值，如 `data.temp`；非 JSON 载荷当作字符串。\n\n\
                         可写点位下发到「下发主题」，载荷就是值的 JSON 标量。"
                            .into(),
                    ),
                    ..Default::default()
                },
                address: None,
            },
        }
    }
}

impl Default for MqttProtocol {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Deserialize)]
struct Cfg {
    url: String,
    #[serde(default)]
    username: Option<String>,
    #[serde(default)]
    password: Option<String>,
}

type Subs = Arc<RwLock<Vec<(Point, mpsc::Sender<Sample>)>>>;
type Last = Arc<RwLock<HashMap<i64, Sample>>>;

pub struct MqttSession {
    client: rumqttc::AsyncClient,
    last: Last,
    subs: Subs,
    handle: Mutex<Option<JoinHandle<()>>>,
}

fn extract(point: &Point, payload: &[u8]) -> Result<Value> {
    let path = point
        .decode
        .get("path")
        .and_then(Json::as_str)
        .unwrap_or("");
    let ty = point
        .decode
        .get("type")
        .and_then(Json::as_str)
        .unwrap_or("auto");
    let doc: Json = match serde_json::from_slice(payload) {
        Ok(j) => j,
        // non-JSON payload → treat the whole thing as the value
        Err(_) => match std::str::from_utf8(payload) {
            Ok(s) => return coerce(Json::String(s.trim().to_string()), ty),
            Err(_) => return Err(Error::msg("载荷既不是 JSON 也不是 UTF-8")),
        },
    };
    let v = json_path(&doc, path).ok_or_else(|| Error::msg(format!("路径 {path:?} 不存在")))?;
    coerce(v.clone(), ty)
}

#[async_trait]
impl Session for MqttSession {
    fn supports_subscribe(&self) -> bool {
        true
    }

    async fn read(&self, points: &[Point]) -> Vec<Sample> {
        let last = self.last.read().unwrap();
        points
            .iter()
            .map(|p| {
                last.get(&p.id)
                    .cloned()
                    .unwrap_or_else(|| Sample::err(p.id, "尚无数据"))
            })
            .collect()
    }

    async fn write(&self, point: &Point, value: Value) -> Result<Value> {
        if !point.rw.write() {
            return Err(Error::msg("点位为只读"));
        }
        let topic = point
            .decode
            .get("writeTopic")
            .and_then(Json::as_str)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .unwrap_or_else(|| format!("{}/set", point.address));
        let payload = serde_json::to_vec(&value)?;
        self.client
            .publish(topic, rumqttc::QoS::AtLeastOnce, false, payload)
            .await
            .map_err(|e| Error::msg(format!("publish 失败: {e}")))?;
        Ok(value)
    }

    async fn subscribe(&self, points: &[Point], tx: mpsc::Sender<Sample>) -> Result<()> {
        // subscribe first (awaits), then register — never hold the std lock across an await
        let mut seen = std::collections::HashSet::new();
        for p in points {
            if seen.insert(p.address.clone()) {
                self.client
                    .subscribe(&p.address, rumqttc::QoS::AtLeastOnce)
                    .await
                    .map_err(|e| Error::msg(format!("subscribe {} 失败: {e}", p.address)))?;
            }
        }
        let mut subs = self.subs.write().unwrap();
        for p in points {
            subs.push((p.clone(), tx.clone()));
        }
        Ok(())
    }

    async fn ping(&self) -> Result<()> {
        match self.handle.lock().await.as_ref() {
            Some(h) if h.is_finished() => Err(Error::msg("event loop 已停止")),
            Some(_) => Ok(()),
            None => Err(Error::msg("event loop 未启动")),
        }
    }
}

#[async_trait]
impl Protocol for MqttProtocol {
    fn meta(&self) -> &ProtocolMeta {
        &self.meta
    }

    async fn open(&self, dev: &Device) -> Result<Arc<dyn Session>> {
        let cfg: Cfg =
            serde_json::from_value(dev.config.clone()).map_err(|e| Error::Config(e.to_string()))?;
        let client_id = dev
            .config
            .get("clientId")
            .and_then(Json::as_str)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .unwrap_or_else(|| {
                format!(
                    "lotus-{}-{}",
                    dev.id,
                    &dev.name
                        .chars()
                        .take(16)
                        .collect::<String>()
                        .replace(' ', "_")
                )
            });
        let (client, ev) = connect(
            &cfg.url,
            cfg.username.as_deref(),
            cfg.password.as_deref(),
            &client_id,
        )
        .await?;
        let last: Last = Arc::new(RwLock::new(HashMap::new()));
        let subs: Subs = Arc::new(RwLock::new(Vec::new()));
        let handle = spawn_event_loop(ev, {
            let last = last.clone();
            let subs = subs.clone();
            move |topic, payload| {
                let subs = subs.read().unwrap().clone();
                for (p, tx) in subs {
                    if !topic_matches(&p.address, &topic) {
                        continue;
                    }
                    let s = extract(&p, &payload)
                        .map(|v| Sample::ok(p.id, v))
                        .unwrap_or_else(|e| Sample::err(p.id, e.to_string()));
                    if s.is_ok() {
                        last.write().unwrap().insert(p.id, s.clone());
                    }
                    // monitoring: never block the event loop on a slow consumer
                    let _ = tx.try_send(s);
                }
            }
        });
        tracing::info!(device = %dev.name, url = %cfg.url, "mqtt connected");
        Ok(Arc::new(MqttSession {
            client,
            last,
            subs,
            handle: Mutex::new(Some(handle)),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_and_topics() {
        assert_eq!(parse_url("tcp://h:1883").unwrap(), ("h".into(), 1883));
        assert_eq!(parse_url("mqtt://h").unwrap(), ("h".into(), 1883));
        assert!(parse_url("ssl://h:1").is_err());
        assert!(parse_url("h:1883").is_err());
        assert!(topic_matches("a/b", "a/b"));
        assert!(!topic_matches("a/b", "a/b/c"));
        assert!(topic_matches("a/+/c", "a/b/c"));
        assert!(!topic_matches("a/+/c", "a/b/d"));
        assert!(topic_matches("a/#", "a/b/c/d"));
        assert!(!topic_matches("a/#", "ab/c"));
    }

    fn pt(addr: &str, path: &str, ty: &str) -> Point {
        Point {
            id: 1,
            group_id: 1,
            name: "t".into(),
            address: addr.into(),
            rw: Rw::R,
            decode: json!({"path":path,"type":ty}),
            unit: None,
            description: None,
        }
    }

    #[test]
    fn extract_paths() {
        let p = pt("t", "data.temp", "number");
        assert_eq!(
            extract(&p, br#"{"data":{"temp":"25.6"}}"#).unwrap(),
            Value::Float(25.6)
        );
        let p = pt("t", "", "string");
        assert_eq!(extract(&p, b"hello").unwrap(), Value::Text("hello".into()));
        let p = pt("t", "data.x", "auto");
        assert!(extract(&p, br#"{"data":{"y":1}}"#).is_err());
    }
}
