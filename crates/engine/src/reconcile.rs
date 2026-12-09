//! The single hot-reload mechanism. Any handler that changes device / group / point / sink /
//! plugin rows calls `Engine::bump()`; this loop reloads the whole plan from SQLite and diffs it
//! against the running tasks by config hash — spawn new, abort removed, restart changed.
use crate::alarm::{self, Rule};
use crate::poller;
use crate::{store, Engine, Event};
use lotus_core::*;
use lotus_drivers::sinks::build_sink;
use serde::Serialize;
use serde_json::{json, Value as Json};
use sqlx::Row;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use tokio::sync::broadcast;
use tokio::task::JoinHandle;

pub struct GroupPlan {
    pub group: Group,
    pub device: Device,
    pub points: Vec<Point>,
    pub hash: u64,
}

pub struct SinkPlan {
    pub id: i64,
    pub name: String,
    pub kind: String,
    pub config: Json,
    pub groups: Vec<i64>,
    pub hash: u64,
}

pub struct Plan {
    pub groups: Vec<GroupPlan>,
    pub sinks: Vec<SinkPlan>,
    pub rules: HashMap<i64, Vec<Rule>>,
}

fn hash_of<T: Serialize>(t: &T) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    serde_json::to_string(t).unwrap_or_default().hash(&mut h);
    h.finish()
}

pub async fn load(db: &sqlx::SqlitePool) -> Result<Plan> {
    let devices = store::all_devices(db).await?;
    let groups = store::all_groups(db).await?;
    let points = store::all_points(db).await?;
    let dev_by_id: HashMap<i64, Device> = devices.into_iter().map(|d| (d.id, d)).collect();
    let mut pts_by_group: HashMap<i64, Vec<Point>> = HashMap::new();
    for p in points {
        pts_by_group.entry(p.group_id).or_default().push(p);
    }

    let mut out = Vec::new();
    for g in groups {
        if !g.enabled {
            continue;
        }
        let Some(d) = dev_by_id.get(&g.device_id) else {
            continue;
        };
        if !d.enabled {
            continue;
        }
        let pts = pts_by_group.remove(&g.id).unwrap_or_default();
        let hash = hash_of(&(&g.interval_ms, &g.timeout_ms, &d.protocol, &d.config, &pts));
        out.push(GroupPlan {
            group: g,
            device: d.clone(),
            points: pts,
            hash,
        });
    }
    // An enabled device without any enabled group still gets a link task (placeholder group) so its
    // status reflects the connection rather than waiting for points to exist.
    let planned: HashSet<i64> = out.iter().map(|p| p.device.id).collect();
    for d in dev_by_id.into_values().filter(|d| d.enabled && !planned.contains(&d.id)) {
        out.push(GroupPlan {
            group: Group { id: -d.id, device_id: d.id, name: String::new(), interval_ms: 5000, timeout_ms: 3000, enabled: true },
            device: d,
            points: vec![],
            hash: hash_of(&(&5000i64, &3000i64, "link")),
        });
    }

    let rows = sqlx::query(
        "SELECT s.*, (SELECT GROUP_CONCAT(group_id) FROM sink_group WHERE sink_id = s.id) AS groups FROM sink s WHERE s.enabled = 1 ORDER BY s.id",
    )
    .fetch_all(db)
    .await
    .map_err(|e| Error::msg(e.to_string()))?;
    // plugin id → (command, plugin name); the name tags the plugin's log ring
    let plugin_cmds: HashMap<i64, (String, String)> =
        sqlx::query("SELECT id, name, command FROM plugin WHERE enabled = 1 AND kind = 'sink'")
            .fetch_all(db)
            .await
            .map_err(|e| Error::msg(e.to_string()))?
            .iter()
            .map(|r| {
                (
                    r.try_get::<i64, _>("id").unwrap_or(0),
                    (r.try_get::<String, _>("command").unwrap_or_default(), r.try_get::<String, _>("name").unwrap_or_default()),
                )
            })
            .collect();

    let mut sinks = Vec::new();
    for r in &rows {
        let id: i64 = r.try_get("id").map_err(crate::store::err)?;
        let name: String = r.try_get("name").map_err(crate::store::err)?;
        let kind: String = r.try_get("kind").map_err(crate::store::err)?;
        let config = store::json_col(r, "config");
        let groups: Vec<i64> = r
            .try_get::<Option<String>, _>("groups")
            .map_err(crate::store::err)?
            .unwrap_or_default()
            .split(',')
            .filter_map(|s| s.trim().parse().ok())
            .collect();
        // `plugin` sinks resolve to an exec sink with the registered command
        let (kind, config) = if kind == "plugin" {
            let Some((cmd, plugin_name)) = config
                .get("pluginId")
                .and_then(Json::as_i64)
                .and_then(|pid| plugin_cmds.get(&pid))
            else {
                tracing::warn!(sink = %name, "plugin sink has no enabled plugin");
                continue;
            };
            let mut c = json!({ "command": cmd, "params": lotus_core::sink_params(&config), "pluginName": plugin_name });
            if let Some(t) = config.get("timeoutMs") {
                c["timeoutMs"] = t.clone();
            }
            ("exec".to_string(), c)
        } else {
            (kind, config)
        };
        let hash = hash_of(&(&kind, &config, &groups));
        sinks.push(SinkPlan {
            id,
            name,
            kind,
            config,
            groups,
            hash,
        });
    }

    Ok(Plan {
        groups: out,
        sinks,
        rules: alarm::load_rules(db).await?,
    })
}

type RunningGroups = HashMap<i64, (u64, JoinHandle<()>)>;
type RunningSinks = HashMap<i64, (u64, Arc<dyn Sink>, JoinHandle<()>)>;

fn reconcile_groups(engine: &Arc<Engine>, running: &mut RunningGroups, want: Vec<GroupPlan>) {
    let want_ids: HashSet<i64> = want.iter().map(|g| g.group.id).collect();
    running.retain(|id, (_, h)| {
        if want_ids.contains(id) {
            true
        } else {
            h.abort();
            tracing::info!(group = id, "polling stopped");
            false
        }
    });
    for g in want {
        let id = g.group.id;
        let needs_spawn = match running.get(&id) {
            Some((hash, _)) => *hash != g.hash,
            None => true,
        };
        if needs_spawn {
            if let Some((_, h)) = running.remove(&id) {
                h.abort();
            }
            let e = engine.clone();
            running.insert(id, (g.hash, tokio::spawn(poller::run_group(e, g))));
        }
    }
}

async fn reconcile_sinks(engine: &Arc<Engine>, running: &mut RunningSinks, want: Vec<SinkPlan>) {
    let want_ids: HashSet<i64> = want.iter().map(|s| s.id).collect();
    running.retain(|id, (_, s, h)| {
        if want_ids.contains(id) {
            true
        } else {
            h.abort();
            tokio::spawn({
                let s = s.clone();
                async move { s.close().await }
            });
            false
        }
    });
    for sp in want {
        let changed = match running.get(&sp.id) {
            Some((hash, _, _)) => *hash != sp.hash,
            None => true,
        };
        if !changed {
            continue;
        }
        if let Some((_, s, h)) = running.remove(&sp.id) {
            h.abort();
            s.close().await;
        }
        match build_sink(&sp.kind, &sp.config).await {
            Ok(sink) => {
                tracing::info!(sink = %sp.name, kind = %sp.kind, groups = ?sp.groups, "sink started");
                let task = tokio::spawn(run_sink(engine.clone(), sink.clone(), sp.groups.clone()));
                running.insert(sp.id, (sp.hash, sink, task));
            }
            Err(e) => tracing::error!(sink = %sp.name, "sink build failed: {e}"),
        }
    }
}

async fn run_sink(engine: Arc<Engine>, sink: Arc<dyn Sink>, groups: Vec<i64>) {
    let mut rx = engine.bus.subscribe();
    loop {
        match rx.recv().await {
            Ok(Event::Batch(b)) if groups.contains(&b.group_id) => {
                if let Err(e) = sink.send(&SinkEvent::Batch(b)).await {
                    tracing::warn!("sink send failed: {e}");
                }
            }
            Ok(Event::Alarm(a)) => {
                if let Err(e) = sink.send(&SinkEvent::Alarm(a)).await {
                    tracing::warn!("sink send alarm failed: {e}");
                }
            }
            Ok(_) => {}
            Err(broadcast::error::RecvError::Lagged(n)) => {
                tracing::warn!("sink lagged, {n} events skipped")
            }
            Err(_) => break,
        }
    }
}

pub async fn run(engine: Arc<Engine>) {
    let mut ver = engine.version_rx();
    let mut groups: RunningGroups = HashMap::new();
    let mut sinks: RunningSinks = HashMap::new();
    loop {
        match load(&engine.db).await {
            Ok(plan) => {
                tracing::info!(groups = plan.groups.len(), sinks = plan.sinks.len(), rules = plan.rules.len(), "plan applied");
                *engine.rules.write().unwrap() = plan.rules;
                reconcile_groups(&engine, &mut groups, plan.groups);
                reconcile_sinks(&engine, &mut sinks, plan.sinks).await;
            }
            Err(e) => tracing::error!("load plan failed: {e}"),
        }
        if ver.changed().await.is_err() {
            break;
        }
    }
}
