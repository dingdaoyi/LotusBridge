//! Latest value per point, fed from the bus. v1's cache never expired — this one records `ts`
//! so callers can decide freshness, and the API does a one-shot read when stale.
use lotus_core::Sample;
use std::collections::HashMap;
use std::sync::RwLock;

#[derive(Default)]
pub struct Cache {
    inner: RwLock<HashMap<i64, Sample>>,
}

impl Cache {
    pub fn put(&self, s: Sample) {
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
    }
}
