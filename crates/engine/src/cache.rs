//! Latest value per point, fed from the bus. v1's cache never expired — this one records `ts`
//! so callers can decide freshness, and the API does a one-shot read when stale.
//! Also keeps a short in-memory history per point for the UI's trend view; anything longer-term
//! belongs downstream (north sinks / time-series store).
use chrono::{DateTime, Utc};
use lotus_core::Sample;
use serde::Serialize;
use std::collections::{HashMap, VecDeque};
use std::sync::RwLock;

/// Samples kept per point for the local trend view (1000 at 5 s ≈ 83 min).
pub const HISTORY_CAP: usize = 1000;

#[derive(Default)]
pub struct Cache {
    inner: RwLock<HashMap<i64, Sample>>,
    history: RwLock<HashMap<i64, VecDeque<Sample>>>,
}

impl Cache {
    pub fn put(&self, s: Sample) {
        self.history.write().unwrap().entry(s.point_id).or_default().push_back(s.clone());
        if let Some(h) = self.history.write().unwrap().get_mut(&s.point_id) {
            while h.len() > HISTORY_CAP {
                h.pop_front();
            }
        }
        if s.is_ok() {
            self.inner.write().unwrap().insert(s.point_id, s);
        } else {
            // keep the last good value, but remember the error
            let mut m = self.inner.write().unwrap();
            if let Some(prev) = m.get_mut(&s.point_id) {
                prev.error = s.error;
                prev.ts = s.ts;
            }
        }
    }

    pub fn get(&self, point_id: i64) -> Option<Sample> {
        self.inner.read().unwrap().get(&point_id).cloned()
    }

    /// Oldest-first recent samples of a point (at most `limit`).
    pub fn history(&self, point_id: i64, limit: usize) -> Vec<Sample> {
        let h = self.history.read().unwrap();
        let Some(v) = h.get(&point_id) else { return vec![] };
        v.iter().skip(v.len().saturating_sub(limit)).cloned().collect()
    }

    /// The cached sample if it can be served without touching the device.
    pub fn fresh(&self, point_id: i64, ttl: std::time::Duration) -> Option<Sample> {
        let s = self.get(point_id)?;
        (!needs_read(Some(&s), ttl, chrono::Utc::now())).then_some(s)
    }
}

/// Decide whether a cached sample can be served or the device must be read:
/// no cache, older than `ttl`, or the latest poll errored → read.
pub fn needs_read(
    cached: Option<&Sample>,
    ttl: std::time::Duration,
    now: chrono::DateTime<chrono::Utc>,
) -> bool {
    match cached {
        None => true,
        Some(s) => {
            let age = now.signed_duration_since(s.ts).to_std().unwrap_or(ttl);
            age > ttl || s.value.is_none() || s.error.is_some()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use std::time::Duration;

    #[test]
    fn cache_keeps_last_good_value_and_expires() {
        let c = Cache::default();
        assert!(needs_read(
            c.get(1).as_ref(),
            Duration::from_secs(5),
            Utc::now()
        ));
        c.put(Sample::ok(1, lotus_core::Value::Int(7)));
        assert!(!needs_read(
            c.get(1).as_ref(),
            Duration::from_secs(5),
            Utc::now()
        ));
        c.put(Sample::err(1, "timeout"));
        let s = c.get(1).unwrap();
        assert_eq!(
            s.value,
            Some(lotus_core::Value::Int(7)),
            "last good value retained"
        );
        assert!(
            needs_read(Some(&s), Duration::from_secs(5), Utc::now()),
            "but an errored sample is stale for callers"
        );
        let later = Utc::now() + chrono::Duration::seconds(60);
        c.put(Sample::ok(1, lotus_core::Value::Int(8)));
        assert!(
            needs_read(c.get(1).as_ref(), Duration::from_secs(5), later),
            "ttl exceeded"
        );
        assert_eq!(c.history(1, 10).len(), 3, "history keeps every sample, errors included");
        assert_eq!(c.history(1, 1).len(), 1, "history honours limit, newest kept");
        assert!(c.history(2, 10).is_empty(), "unknown point has no history");
    }
}

/// Last lines a plugin wrote to stderr, per plugin, for the UI's 「日志」 dialog.
#[derive(Debug, Clone, Serialize)]
pub struct PluginLogLine {
    pub ts: DateTime<Utc>,
    pub line: String,
}

pub const PLUGIN_LOG_CAP: usize = 500;

#[derive(Default)]
pub struct PluginLogs {
    inner: RwLock<HashMap<String, VecDeque<PluginLogLine>>>,
}

impl PluginLogs {
    pub fn push(&self, plugin: &str, line: &str) {
        if plugin.is_empty() || plugin == "describe" {
            return;
        }
        let mut m = self.inner.write().unwrap();
        let q = m.entry(plugin.to_string()).or_default();
        q.push_back(PluginLogLine { ts: Utc::now(), line: line.to_string() });
        while q.len() > PLUGIN_LOG_CAP {
            q.pop_front();
        }
    }

    pub fn tail(&self, plugin: &str, limit: usize) -> Vec<PluginLogLine> {
        let m = self.inner.read().unwrap();
        let Some(q) = m.get(plugin) else { return vec![] };
        q.iter().skip(q.len().saturating_sub(limit)).cloned().collect()
    }

    pub fn clear(&self, plugin: &str) {
        self.inner.write().unwrap().remove(plugin);
    }
}

#[cfg(test)]
mod log_tests {
    use super::*;

    #[test]
    fn plugin_log_ring_keeps_tail_and_ignores_describe() {
        let l = PluginLogs::default();
        l.push("describe", "noise");
        for i in 0..(PLUGIN_LOG_CAP + 20) {
            l.push("p", &format!("line {i}"));
        }
        let t = l.tail("p", usize::MAX);
        assert_eq!(t.len(), PLUGIN_LOG_CAP);
        assert_eq!(t[0].line, "line 20");
        assert!(l.tail("describe", 10).is_empty());
        l.clear("p");
        assert!(l.tail("p", 10).is_empty());
    }
}
