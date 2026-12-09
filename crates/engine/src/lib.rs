//! LotusBridge runtime: a reconcile loop that turns the SQLite config into polling/sink tasks,
//! a value cache, and an alarm engine, all connected by one broadcast bus.
pub mod alarm;
pub mod cache;
pub mod poller;
pub mod reconcile;
pub mod store;

pub use cache::Cache;
use lotus_core::{AlarmEvent, Batch, Protocol, Result, Sample, Value};
use lotus_drivers::Registry;
use serde::Serialize;
use serde_json::Value as Json;
use std::collections::HashMap;
use std::sync::{Arc, RwLock};
use tokio::sync::{broadcast, watch};

/// Everything that flows over the bus. Serialized with a `type` tag for WebSocket clients.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Event {
    Batch(Batch),
    Alarm(AlarmEvent),
    Status {
        device_id: i64,
        state: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },
}

pub struct Engine {
    pub db: sqlx::SqlitePool,
    registry: RwLock<Registry>,
    pub bus: broadcast::Sender<Event>,
    pub cache: Cache,
    status: RwLock<HashMap<i64, (String, Option<String>)>>,
    ver: watch::Sender<u64>,
    /// point_id → enabled rules; reloaded by the reconciler, read by the alarm task
    pub rules: Arc<RwLock<HashMap<i64, Vec<alarm::Rule>>>>,
    pub logs: cache::PluginLogs,
}

impl Engine {
    pub fn new(db: sqlx::SqlitePool, registry: Registry) -> Arc<Self> {
        let (bus, _) = broadcast::channel(1024);
        let (ver, _) = watch::channel(0u64);
        let me = Arc::new(Self {
            db,
            registry: RwLock::new(registry),
            bus,
            cache: Cache::default(),
            status: RwLock::new(HashMap::new()),
            ver,
            rules: Arc::new(RwLock::new(HashMap::new())),
            logs: cache::PluginLogs::default(),
        });
        // plugins' stderr → per-plugin log ring (one global hook; the engine outlives all procs)
        let weak = Arc::downgrade(&me);
        lotus_drivers::exec::set_stderr_hook(Box::new(move |plugin, line| {
            if let Some(e) = weak.upgrade() {
                e.logs.push(plugin, line);
            }
        }));
        me
    }

    /// Start the reconcile loop, cache writer and alarm engine, and trigger the first load.
    pub fn spawn(self: &Arc<Self>) {
        tokio::spawn(reconcile::run(self.clone()));
        tokio::spawn(cache_task(self.clone()));
        alarm::spawn(self.clone());
        self.bump();
    }

    pub fn protocol(&self, name: &str) -> Option<Arc<dyn Protocol>> {
        self.registry.read().unwrap().get(name)
    }

    pub fn replace_registry(&self, r: Registry) {
        *self.registry.write().unwrap() = r;
    }

    /// Signal that configuration changed; the reconciler reloads and diffs.
    pub fn bump(&self) {
        self.ver.send_modify(|v| *v += 1);
    }

    pub fn version_rx(&self) -> watch::Receiver<u64> {
        self.ver.subscribe()
    }

    pub fn set_status(&self, device_id: i64, state: &str, reason: Option<String>) {
        let changed = {
            let mut m = self.status.write().unwrap();
            match m.get(&device_id) {
                Some((s, r)) if s == state && r == &reason => false,
                _ => {
                    m.insert(device_id, (state.to_string(), reason.clone()));
                    true
                }
            }
        };
        if changed {
            let _ = self.bus.send(Event::Status {
                device_id,
                state: state.to_string(),
                reason,
            });
        }
    }

    pub fn statuses(&self) -> HashMap<i64, (String, Option<String>)> {
        self.status.read().unwrap().clone()
    }

    pub fn status_of(&self, device_id: i64) -> (String, Option<String>) {
        self.status
            .read()
            .unwrap()
            .get(&device_id)
            .cloned()
            .unwrap_or_else(|| ("unknown".into(), None))
    }

    /// One-shot read for `GET /points/{id}/value` when the cache is stale.
    pub async fn read_once(&self, point: &lotus_core::Point, dev: &lotus_core::Device) -> Sample {
        let Some(proto) = self.protocol(&dev.protocol) else {
            return Sample::err(point.id, format!("协议 {} 未注册", dev.protocol));
        };
        let sess = match proto.open(dev).await {
            Ok(s) => s,
            Err(e) => return Sample::err(point.id, e.to_string()),
        };
        let mut s = match sess.read(std::slice::from_ref(point)).await.pop() {
            Some(s) => s,
            None => Sample::err(point.id, "驱动未返回"),
        };
        s.ts = chrono::Utc::now();
        self.cache.put(s.clone());
        s
    }

    pub async fn write(
        &self,
        point: &lotus_core::Point,
        dev: &lotus_core::Device,
        value: Value,
    ) -> Result<Value> {
        let proto = self
            .protocol(&dev.protocol)
            .ok_or_else(|| lotus_core::Error::msg(format!("协议 {} 未注册", dev.protocol)))?;
        let sess = proto.open(dev).await?;
        let v = sess.write(point, value).await?;
        self.cache.put(Sample::ok(point.id, v.clone()));
        Ok(v)
    }

    pub fn registry(&self) -> Registry {
        self.registry.read().unwrap().clone()
    }

    pub fn cache(&self) -> &Cache {
        &self.cache
    }
}

async fn cache_task(engine: Arc<Engine>) {
    let mut rx = engine.bus.subscribe();
    while let Ok(ev) = rx.recv().await {
        if let Event::Batch(b) = ev {
            for s in b.samples {
                engine.cache.put(s);
            }
        }
    }
}

/// Convenience for handlers: `(state, reason)` as JSON.
pub fn status_json(engine: &Engine) -> Json {
    serde_json::to_value(engine.statuses().into_iter().map(|(id, (state, reason))| {
        serde_json::json!({"deviceId": id, "state": state, "reason": reason})
    }).collect::<Vec<_>>())
    .unwrap_or_default()
}
