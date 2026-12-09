//! 系统管理：设置、运行信息、整站配置导入导出。
use crate::error::{ok, ApiResult, AppError, R};
use crate::state::AppState;
use axum::extract::State;
use axum::Json as Body;
use serde_json::{json, Map, Value as Json};
use sqlx::{Column, Row};
use std::collections::BTreeMap;

const TABLES: &[&str] = &[
    "device",
    "point_group",
    "point",
    "sink",
    "sink_group",
    "alarm_rule",
    "plugin",
];

pub async fn get_settings(State(app): State<AppState>) -> ApiResult<BTreeMap<String, String>> {
    let rows = sqlx::query("SELECT key, value FROM setting ORDER BY key")
        .fetch_all(&app.db)
        .await?;
    let mut m = BTreeMap::new();
    for r in rows {
        let k: String = r.try_get("key")?;
        if k.starts_with('_') {
            continue; // internal (e.g. _jwtSecret)
        }
        m.insert(k, r.try_get("value")?);
    }
    Ok(R::ok(m))
}

pub async fn put_settings(
    State(app): State<AppState>,
    Body(body): Body<Map<String, Json>>,
) -> ApiResult<serde_json::Value> {
    for (k, v) in &body {
        if *k == "pluginCenterUrl" {
            crate::routes::north::invalidate_center_cache();
        }
        let val = match v {
            Json::String(s) => s.clone(),
            other => other.to_string(),
        };
        sqlx::query("INSERT INTO setting (key, value) VALUES (?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value")
            .bind(k)
            .bind(val)
            .execute(&app.db)
            .await?;
    }
    app.engine.bump();
    Ok(ok())
}

/// Alarms older than this are deleted so a long-running box does not grow without bound.
pub const ALARM_RETENTION_DAYS: i64 = 90;

/// Hourly retention sweep for the alarm table.
pub async fn prune_alarms(db: sqlx::SqlitePool) {
    loop {
        let cutoff = (chrono::Utc::now() - chrono::Duration::days(ALARM_RETENTION_DAYS)).to_rfc3339();
        match sqlx::query("DELETE FROM alarm WHERE triggered_at < ?").bind(&cutoff).execute(&db).await {
            Ok(r) if r.rows_affected() > 0 => tracing::info!(removed = r.rows_affected(), "alarm retention"),
            Ok(_) => {}
            Err(e) => tracing::warn!("alarm retention failed: {e}"),
        }
        tokio::time::sleep(std::time::Duration::from_secs(3600)).await;
    }
}

pub async fn info(State(app): State<AppState>) -> ApiResult<Json> {
    let started = app.started_at;
    let mut counts = Map::new();
    for t in TABLES {
        let n: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT COUNT(*) FROM {t}")))
            .fetch_one(&app.db)
            .await?;
        counts.insert(t.to_string(), json!(n));
    }
    let db_size: i64 = sqlx::query_scalar(
        "SELECT page_count * page_size FROM pragma_page_count(), pragma_page_size()",
    )
    .fetch_one(&app.db)
    .await
    .unwrap_or(0);
    Ok(R::ok(json!({
        "dbPath": app.cfg.db,
        "port": app.cfg.port,
        "pluginCenterUrl": crate::routes::north::center_url(&app).await,
        "historyCapPerPoint": lotus_engine::cache::HISTORY_CAP,
        "alarmRetentionDays": ALARM_RETENTION_DAYS,
        // true while "admin" still logs in, wherever it comes from (config default or a stored hash)
        "defaultPassword": crate::auth::verify_password(&app, "admin").await,
        "version": env!("CARGO_PKG_VERSION"),
        "arch": std::env::consts::ARCH,
        "os": std::env::consts::OS,
        "uptimeSec": (chrono::Utc::now() - started).num_seconds(),
        "dbSize": db_size,
        "counts": counts,
        "protocols": app.engine.registry().metas().iter().map(|m| m.name.clone()).collect::<Vec<_>>(),
    })))
}

fn row_json(row: &sqlx::sqlite::SqliteRow) -> Json {
    let mut m = Map::new();
    for c in row.columns() {
        let n = c.name();
        let v = if let Ok(i) = row.try_get::<i64, _>(n) {
            json!(i)
        } else if let Ok(f) = row.try_get::<f64, _>(n) {
            json!(f)
        } else if let Ok(s) = row.try_get::<String, _>(n) {
            json!(s)
        } else {
            Json::Null
        };
        m.insert(n.to_string(), v);
    }
    Json::Object(m)
}

/// Full configuration backup as one JSON document.
pub async fn export(State(app): State<AppState>) -> ApiResult<Json> {
    let mut out = Map::new();
    out.insert("format".into(), json!("lotus-bridge/config"));
    out.insert("version".into(), json!(1));
    out.insert("exportedAt".into(), json!(crate::error::now()));
    for t in TABLES {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!("SELECT * FROM {t}")))
            .fetch_all(&app.db)
            .await?;
        out.insert(
            t.to_string(),
            Json::Array(rows.iter().map(row_json).collect()),
        );
    }
    let settings = sqlx::query("SELECT key, value FROM setting")
        .fetch_all(&app.db)
        .await?;
    let mut sm = Map::new();
    for r in settings {
        sm.insert(
            r.try_get::<String, _>("key").unwrap_or_default(),
            json!(r.try_get::<String, _>("value").unwrap_or_default()),
        );
    }
    out.insert("setting".into(), Json::Object(sm));
    Ok(R::ok(Json::Object(out)))
}

fn bind_json<'q>(
    q: sqlx::query::Query<'q, sqlx::Sqlite, sqlx::sqlite::SqliteArguments>,
    v: &'q Json,
) -> sqlx::query::Query<'q, sqlx::Sqlite, sqlx::sqlite::SqliteArguments> {
    match v {
        Json::Null => q.bind(Option::<String>::None),
        Json::Bool(b) => q.bind(*b as i64),
        Json::Number(n) if n.is_i64() || n.is_u64() => q.bind(n.as_i64().unwrap_or(0)),
        Json::Number(n) => q.bind(n.as_f64().unwrap_or(0.0)),
        Json::String(s) => q.bind(s.clone()),
        other => q.bind(other.to_string()),
    }
}

/// Replace the whole configuration from an export. All-or-nothing.
pub async fn import(State(app): State<AppState>, Body(body): Body<Json>) -> ApiResult<Json> {
    // accept the raw document or the `{code,msg,data}` envelope that `/config/export` returns
    let doc = body.get("data").filter(|d| d.is_object()).unwrap_or(&body);
    if doc.get("format").and_then(Json::as_str) != Some("lotus-bridge/config") {
        return Err(AppError::bad_request("不是 LotusBridge 导出的配置文件"));
    }
    let mut tx = app.db.begin().await?;
    for t in TABLES {
        sqlx::query(sqlx::AssertSqlSafe(format!("DELETE FROM {t}")))
            .execute(&mut *tx)
            .await?;
    }
    let mut imported = Map::new();
    for t in TABLES {
        let Some(rows) = doc.get(*t).and_then(Json::as_array) else {
            continue;
        };
        for r in rows {
            let Some(obj) = r.as_object() else { continue };
            let cols: Vec<&String> = obj.keys().collect();
            let placeholders = vec!["?"; cols.len()].join(",");
            let names = cols
                .iter()
                .map(|s| s.as_str())
                .collect::<Vec<_>>()
                .join(",");
            let mut q = sqlx::query(sqlx::AssertSqlSafe(format!(
                "INSERT INTO {t} ({names}) VALUES ({placeholders})"
            )));
            for c in &cols {
                q = bind_json(q, &obj[*c]);
            }
            q.execute(&mut *tx).await?;
        }
        imported.insert(t.to_string(), json!(rows.len()));
    }
    if let Some(sm) = doc.get("setting").and_then(Json::as_object) {
        sqlx::query("DELETE FROM setting").execute(&mut *tx).await?;
        for (k, v) in sm {
            sqlx::query("INSERT INTO setting (key, value) VALUES (?, ?)")
                .bind(k)
                .bind(
                    v.as_str()
                        .map(String::from)
                        .unwrap_or_else(|| v.to_string()),
                )
                .execute(&mut *tx)
                .await?;
        }
        imported.insert("setting".into(), json!(sm.len()));
    }
    tx.commit().await?;
    crate::registry::rebuild(&app).await?;
    tracing::info!("configuration imported");
    Ok(R::ok(Json::Object(imported)))
}
