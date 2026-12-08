//! Threshold alarms: a rule fires when a point's numeric value leaves `[min, max]` for `for_ms`,
//! and clears when it comes back. The state machine is pure (`step`) so it is unit-tested with a
//! fake clock; the task in `run` just applies the actions.
use crate::Engine;
use lotus_core::{AlarmEvent, Batch, Result, Sample};
use serde_json::Value as Json;
use sqlx::{Row, SqlitePool};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::broadcast;

#[derive(Debug, Clone)]
pub struct Rule {
    pub id: i64,
    pub point_id: i64,
    pub level: String,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub for_ms: i64,
    pub message: Option<String>,
}

impl Rule {
    fn breach(&self, v: f64) -> bool {
        self.min.map_or(false, |m| v < m) || self.max.map_or(false, |m| v > m)
    }
}

#[derive(Debug, Default, Clone)]
pub struct State {
    pub breach_since: Option<Instant>,
    pub active: Option<i64>,
}

#[derive(Debug, PartialEq)]
pub enum Action {
    Nothing,
    Fire,
    Clear,
}

/// One evaluation of `rule` against `v` at `now`.
pub fn step(rule: &Rule, st: &mut State, v: f64, now: Instant) -> Action {
    if rule.breach(v) {
        let since = *st.breach_since.get_or_insert(now);
        if st.active.is_none()
            && now.duration_since(since) >= Duration::from_millis(rule.for_ms.max(0) as u64)
        {
            st.active = Some(0); // caller assigns the real alarm id
            return Action::Fire;
        }
        Action::Nothing
    } else {
        st.breach_since = None;
        if st.active.take().is_some() {
            Action::Clear
        } else {
            Action::Nothing
        }
    }
}

pub fn default_message(b: &Batch, s: &Sample, r: &Rule) -> String {
    let name = b
        .points
        .iter()
        .find(|p| p.id == s.point_id)
        .map(|p| p.name.as_str())
        .unwrap_or("?");
    let v = s.value.as_ref().map(|v| v.to_string()).unwrap_or_default();
    let range = match (r.min, r.max) {
        (Some(a), Some(b)) => format!("[{a}, {b}]"),
        (Some(a), None) => format!("≥ {a}"),
        (None, Some(b)) => format!("≤ {b}"),
        _ => String::new(),
    };
    format!(
        "{}.{}.{} = {} 越限 {}",
        b.device_name, b.group_name, name, v, range
    )
}

pub async fn load_rules(db: &SqlitePool) -> Result<HashMap<i64, Vec<Rule>>> {
    let rows = sqlx::query("SELECT * FROM alarm_rule WHERE enabled = 1 ORDER BY id")
        .fetch_all(db)
        .await
        .map_err(crate::store::err)?;
    let mut m: HashMap<i64, Vec<Rule>> = HashMap::new();
    for r in rows {
        let rule = Rule {
            id: r.try_get("id").map_err(crate::store::err)?,
            point_id: r.try_get("point_id").map_err(crate::store::err)?,
            level: r
                .try_get::<Option<String>, _>("level")
                .map_err(crate::store::err)?
                .unwrap_or_else(|| "warning".into()),
            min: r
                .try_get::<Option<f64>, _>("min")
                .map_err(crate::store::err)?,
            max: r
                .try_get::<Option<f64>, _>("max")
                .map_err(crate::store::err)?,
            for_ms: r
                .try_get::<Option<i64>, _>("for_ms")
                .map_err(crate::store::err)?
                .unwrap_or(0),
            message: r
                .try_get::<Option<String>, _>("message")
                .map_err(crate::store::err)?
                .filter(|s| !s.is_empty()),
        };
        m.entry(rule.point_id).or_default().push(rule);
    }
    Ok(m)
}

async fn insert_alarm(db: &SqlitePool, r: &Rule, s: &Sample, msg: &str) -> Result<i64> {
    let v: Option<Json> = s.value.as_ref().map(|v| serde_json::to_value(v).unwrap());
    let rec = sqlx::query("INSERT INTO alarm (rule_id, point_id, level, message, value, triggered_at) VALUES (?, ?, ?, ?, ?, ?)")
        .bind(r.id)
        .bind(r.point_id)
        .bind(&r.level)
        .bind(msg)
        .bind(v.as_ref().map(|j| j.to_string()))
        .bind(s.ts.to_rfc3339())
        .fetch_one(db)
        .await
        .map_err(|e| lotus_core::Error::msg(e.to_string()))?;
    Ok(rec
        .try_get("last_insert_rowid()")
        .map_err(crate::store::err)?)
}

pub async fn clear_alarm(db: &SqlitePool, id: i64) -> Result<()> {
    sqlx::query("UPDATE alarm SET cleared_at = ? WHERE id = ? AND cleared_at IS NULL")
        .bind(chrono::Utc::now().to_rfc3339())
        .bind(id)
        .execute(db)
        .await
        .map_err(|e| lotus_core::Error::msg(e.to_string()))?;
    Ok(())
}

pub fn spawn(engine: Arc<Engine>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut rx: broadcast::Receiver<crate::Event> = engine.bus.subscribe();
        let mut states: HashMap<i64, State> = HashMap::new();
        while let Ok(ev) = rx.recv().await {
            let crate::Event::Batch(b) = ev else { continue };
            let rules = engine.rules.read().unwrap().clone();
            for s in &b.samples {
                let Some(v) = s.value.as_ref().and_then(|v| v.as_f64()) else {
                    continue;
                };
                for r in rules.get(&s.point_id).into_iter().flatten() {
                    let st = states.entry(r.id).or_default();
                    match step(r, st, v, Instant::now()) {
                        Action::Fire => {
                            let msg = r
                                .message
                                .clone()
                                .unwrap_or_else(|| default_message(&b, s, r));
                            match insert_alarm(&engine.db, r, s, &msg).await {
                                Ok(id) => {
                                    st.active = Some(id);
                                    tracing::warn!(rule = r.id, point = s.point_id, "{msg}");
                                    let _ = engine.bus.send(crate::Event::Alarm(AlarmEvent {
                                        id,
                                        rule_id: r.id,
                                        point_id: r.point_id,
                                        level: r.level.clone(),
                                        message: msg,
                                        value: s.value.clone(),
                                        triggered_at: s.ts,
                                        cleared: false,
                                    }));
                                }
                                Err(e) => tracing::error!("insert alarm failed: {e}"),
                            }
                        }
                        Action::Clear => {
                            if let Some(id) = st.active.take() {
                                if let Err(e) = clear_alarm(&engine.db, id).await {
                                    tracing::error!("clear alarm failed: {e}");
                                }
                                let _ = engine.bus.send(crate::Event::Alarm(AlarmEvent {
                                    id,
                                    rule_id: r.id,
                                    point_id: r.point_id,
                                    level: r.level.clone(),
                                    message: String::new(),
                                    value: Some(lotus_core::Value::Float(v)),
                                    triggered_at: s.ts,
                                    cleared: true,
                                }));
                            }
                        }
                        Action::Nothing => {}
                    }
                }
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(for_ms: i64) -> Rule {
        Rule {
            id: 1,
            point_id: 1,
            level: "warning".into(),
            min: Some(10.0),
            max: Some(20.0),
            for_ms,
            message: None,
        }
    }

    #[test]
    fn immediate_rule_fires_and_clears() {
        let r = rule(0);
        let mut st = State::default();
        let t0 = Instant::now();
        assert_eq!(step(&r, &mut st, 15.0, t0), Action::Nothing);
        assert_eq!(step(&r, &mut st, 25.0, t0), Action::Fire);
        assert_eq!(
            step(&r, &mut st, 26.0, t0),
            Action::Nothing,
            "no double fire"
        );
        assert_eq!(step(&r, &mut st, 18.0, t0), Action::Clear);
        assert_eq!(step(&r, &mut st, 18.0, t0), Action::Nothing);
        assert_eq!(
            step(&r, &mut st, 5.0, t0),
            Action::Fire,
            "below min also fires"
        );
    }

    #[test]
    fn sustained_rule_needs_duration_and_resets_on_recovery() {
        let r = rule(5000);
        let mut st = State::default();
        let t0 = Instant::now();
        assert_eq!(step(&r, &mut st, 30.0, t0), Action::Nothing);
        assert_eq!(
            step(&r, &mut st, 30.0, t0 + Duration::from_millis(4999)),
            Action::Nothing
        );
        assert_eq!(
            step(&r, &mut st, 30.0, t0 + Duration::from_millis(5000)),
            Action::Fire
        );
        assert_eq!(
            step(&r, &mut st, 15.0, t0 + Duration::from_secs(6)),
            Action::Clear
        );
        // a brief recovery resets the breach timer
        assert_eq!(
            step(&r, &mut st, 30.0, t0 + Duration::from_secs(7)),
            Action::Nothing
        );
        assert_eq!(
            step(&r, &mut st, 15.0, t0 + Duration::from_secs(8)),
            Action::Nothing
        );
        assert_eq!(
            step(&r, &mut st, 30.0, t0 + Duration::from_secs(9)),
            Action::Nothing
        );
        assert_eq!(
            step(&r, &mut st, 30.0, t0 + Duration::from_secs(20)),
            Action::Fire,
            "timer restarted at 9s"
        );
    }
}
