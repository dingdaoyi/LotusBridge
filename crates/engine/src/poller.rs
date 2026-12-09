//! One task per `point_group`. Opens a session through the registry, then polls (or subscribes
//! for push drivers) until the session dies or the task is aborted by the reconciler.
//!
//! v1 bugs this fixes: a hung read no longer blocks forever (whole-group `timeout`), a dead
//! device reconnects with backoff instead of taking the loop down, and a device that comes online
//! after startup is picked up without a restart.
use crate::reconcile::GroupPlan;
use crate::Engine;
use lotus_core::*;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::{interval, timeout, MissedTickBehavior};

fn make_batch(plan: &GroupPlan, samples: Vec<Sample>) -> Batch {
    Batch {
        group_id: plan.group.id,
        group_name: plan.group.name.clone(),
        device_id: plan.device.id,
        device_name: plan.device.name.clone(),
        points: plan.points.iter().map(PointInfo::from).collect(),
        samples,
    }
}

pub async fn run_group(engine: Arc<Engine>, plan: GroupPlan) {
    let dev_id = plan.device.id;
    let read_points: Vec<Point> = plan
        .points
        .iter()
        .filter(|p| p.rw.read())
        .cloned()
        .collect();
    let mut backoff = 1u64;
    loop {
        let Some(proto) = engine.protocol(&plan.device.protocol) else {
            engine.set_status(
                dev_id,
                "error",
                Some(format!("协议 {} 未注册", plan.device.protocol)),
            );
            tokio::time::sleep(Duration::from_secs(5)).await;
            continue;
        };
        let kind = proto.meta().kind;
        engine.set_status(dev_id, "connecting", None);
        let sess = match proto.open(&plan.device).await {
            Ok(s) => {
                backoff = 1;
                s
            }
            Err(e) => {
                engine.set_status(dev_id, "offline", Some(e.to_string()));
                tokio::time::sleep(Duration::from_secs(backoff)).await;
                backoff = (backoff * 2).min(30);
                continue;
            }
        };
        engine.set_status(dev_id, "online", None);
        tracing::info!(group = plan.group.id, device = %plan.device.name, interval_ms = plan.group.interval_ms, points = plan.points.len(), "polling started");

        let push_only = !plan.points.is_empty()
            && kind != Kind::Poll
            && sess.supports_subscribe()
            && plan.points.iter().all(|p| !p.rw.write());
        let dead = if push_only {
            run_push(&engine, &plan, sess.as_ref()).await
        } else {
            run_poll(&engine, &plan, sess.as_ref(), &read_points).await
        };
        if dead {
            engine.set_status(dev_id, "offline", Some("连接中断".into()));
        }
        drop(sess);
    }
}

/// Returns `true` when the session is deemed dead and should be reopened.
async fn run_poll(
    engine: &Arc<Engine>,
    plan: &GroupPlan,
    sess: &dyn Session,
    read_points: &[Point],
) -> bool {
    let mut tick = interval(Duration::from_millis(plan.group.interval_ms.max(100) as u64));
    tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let t = Duration::from_millis(plan.group.timeout_ms.max(100) as u64);
    let mut consecutive_failures = 0u32;
    let mut ticks = 0u32;
    loop {
        tick.tick().await;
        ticks += 1;
        let samples = if read_points.is_empty() {
            // link-only task: no data, just make sure the session is still alive now and then
            if ticks % 12 == 0 && sess.ping().await.is_err() {
                return true;
            }
            continue;
        } else {
            match timeout(t, sess.read(read_points)).await {
                Ok(s) => s,
                Err(_) => read_points
                    .iter()
                    .map(|p| Sample::err(p.id, Error::Timeout(t.as_millis() as u64).to_string()))
                    .collect(),
            }
        };
        let all_failed = !samples.is_empty() && samples.iter().all(|s| !s.is_ok());
        consecutive_failures = if all_failed {
            consecutive_failures + 1
        } else {
            0
        };
        let _ = engine
            .bus
            .send(crate::Event::Batch(make_batch(plan, samples)));
        if consecutive_failures >= 3 {
            match sess.ping().await {
                Ok(()) => consecutive_failures = 0,
                Err(e) => {
                    tracing::info!(group = plan.group.id, "session lost: {e}");
                    return true;
                }
            }
        }
    }
}

/// Push mode: the driver calls back whenever data arrives; we batch and forward.
async fn run_push(engine: &Arc<Engine>, plan: &GroupPlan, sess: &dyn Session) -> bool {
    let (tx, mut rx) = mpsc::channel::<Sample>(256);
    if let Err(e) = sess.subscribe(&plan.points, tx).await {
        tracing::error!(group = plan.group.id, "subscribe failed: {e}");
        return true;
    }
    let mut flush = interval(Duration::from_millis(
        plan.group.interval_ms.clamp(200, 1000) as u64,
    ));
    let mut ping = interval(Duration::from_secs(10));
    let mut buf: Vec<Sample> = Vec::new();
    loop {
        tokio::select! {
            s = rx.recv() => match s {
                Some(s) => {
                    buf.push(s);
                    if buf.len() >= 256 {
                        let _ = engine.bus.send(crate::Event::Batch(make_batch(plan, std::mem::take(&mut buf))));
                    }
                }
                None => return true,
            },
            _ = flush.tick() => {
                if !buf.is_empty() {
                    let _ = engine.bus.send(crate::Event::Batch(make_batch(plan, std::mem::take(&mut buf))));
                }
            }
            _ = ping.tick() => {
                if sess.ping().await.is_err() {
                    return true;
                }
            }
        }
    }
}
