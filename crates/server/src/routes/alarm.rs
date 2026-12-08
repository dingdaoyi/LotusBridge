//! 告警规则与消息提醒。
use crate::error::{ok, ApiResult, AppError, R};
use crate::state::AppState;
use axum::extract::{Path, Query, State};
use axum::Json as Body;
use serde::Deserialize;
use serde_json::{json, Value as Json};
use sqlx::Row;

const RULE_SELECT: &str = "SELECT r.*, p.name AS point_name, g.name AS group_name, d.name AS device_name, d.id AS device_id, g.id AS group_id \
 FROM alarm_rule r JOIN point p ON p.id = r.point_id JOIN point_group g ON g.id = p.group_id JOIN device d ON d.id = g.device_id";

fn rule_json(r: &sqlx::sqlite::SqliteRow) -> Result<Json, AppError> {
    Ok(json!({
        "id": r.try_get::<i64,_>("id")?,
        "pointId": r.try_get::<i64,_>("point_id")?,
        "pointName": r.try_get::<String,_>("point_name")?,
        "groupId": r.try_get::<i64,_>("group_id")?,
        "groupName": r.try_get::<String,_>("group_name")?,
        "deviceId": r.try_get::<i64,_>("device_id")?,
        "deviceName": r.try_get::<String,_>("device_name")?,
        "level": r.try_get::<String,_>("level")?,
        "min": r.try_get::<Option<f64>,_>("min")?,
        "max": r.try_get::<Option<f64>,_>("max")?,
        "forMs": r.try_get::<i64,_>("for_ms")?,
        "message": r.try_get::<Option<String>,_>("message")?,
        "enabled": r.try_get::<i64,_>("enabled")? != 0,
    }))
}

#[derive(Deserialize, Default)]
pub struct RuleQuery {
    #[serde(rename = "pointId")]
    point_id: Option<i64>,
}

pub async fn list_rules(
    State(app): State<AppState>,
    Query(q): Query<RuleQuery>,
) -> ApiResult<Vec<Json>> {
    let rows = match q.point_id {
        Some(p) => {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "{RULE_SELECT} WHERE r.point_id = ? ORDER BY r.id"
            )))
            .bind(p)
            .fetch_all(&app.db)
            .await?
        }
        None => {
            sqlx::query(sqlx::AssertSqlSafe(format!("{RULE_SELECT} ORDER BY r.id")))
                .fetch_all(&app.db)
                .await?
        }
    };
    Ok(R::ok(rows.iter().map(rule_json).collect::<Result<_, _>>()?))
}

#[derive(Deserialize)]
pub struct RuleBody {
    #[serde(rename = "pointId")]
    point_id: i64,
    #[serde(default = "d_level")]
    level: String,
    min: Option<f64>,
    max: Option<f64>,
    #[serde(rename = "forMs", default)]
    for_ms: i64,
    message: Option<String>,
    #[serde(default = "yes")]
    enabled: bool,
}
fn d_level() -> String {
    "warning".into()
}
fn yes() -> bool {
    true
}

fn validate_rule(b: &RuleBody) -> Result<(), AppError> {
    if !matches!(b.level.as_str(), "info" | "warning" | "critical") {
        return Err(AppError::bad_request("级别应为 info / warning / critical"));
    }
    if b.min.is_none() && b.max.is_none() {
        return Err(AppError::bad_request("上下限至少填一个"));
    }
    if let (Some(a), Some(z)) = (b.min, b.max) {
        if a >= z {
            return Err(AppError::bad_request("下限必须小于上限"));
        }
    }
    if b.for_ms < 0 {
        return Err(AppError::bad_request("持续时间不能为负"));
    }
    Ok(())
}

pub async fn create_rule(State(app): State<AppState>, Body(b): Body<RuleBody>) -> ApiResult<Json> {
    validate_rule(&b)?;
    lotus_engine::store::point_by_id(&app.db, b.point_id)
        .await?
        .ok_or_else(|| AppError::not_found("点位"))?;
    let r = sqlx::query("INSERT INTO alarm_rule (point_id, level, min, max, for_ms, message, enabled) VALUES (?, ?, ?, ?, ?, ?, ?) RETURNING id")
        .bind(b.point_id)
        .bind(&b.level)
        .bind(b.min)
        .bind(b.max)
        .bind(b.for_ms)
        .bind(b.message.as_deref().filter(|s| !s.is_empty()))
        .bind(b.enabled as i64)
        .fetch_one(&app.db)
        .await?;
    app.engine.bump();
    let id: i64 = r.try_get("id")?;
    let row = sqlx::query(sqlx::AssertSqlSafe(format!("{RULE_SELECT} WHERE r.id = ?")))
        .bind(id)
        .fetch_one(&app.db)
        .await?;
    Ok(R::ok(rule_json(&row)?))
}

pub async fn update_rule(
    State(app): State<AppState>,
    Path(id): Path<i64>,
    Body(b): Body<RuleBody>,
) -> ApiResult<Json> {
    validate_rule(&b)?;
    let r = sqlx::query("UPDATE alarm_rule SET point_id = ?, level = ?, min = ?, max = ?, for_ms = ?, message = ?, enabled = ? WHERE id = ?")
        .bind(b.point_id)
        .bind(&b.level)
        .bind(b.min)
        .bind(b.max)
        .bind(b.for_ms)
        .bind(b.message.as_deref().filter(|s| !s.is_empty()))
        .bind(b.enabled as i64)
        .bind(id)
        .execute(&app.db)
        .await?;
    if r.rows_affected() == 0 {
        return Err(AppError::not_found("规则"));
    }
    app.engine.bump();
    let row = sqlx::query(sqlx::AssertSqlSafe(format!("{RULE_SELECT} WHERE r.id = ?")))
        .bind(id)
        .fetch_one(&app.db)
        .await?;
    Ok(R::ok(rule_json(&row)?))
}

pub async fn delete_rule(
    State(app): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<serde_json::Value> {
    let r = sqlx::query("DELETE FROM alarm_rule WHERE id = ?")
        .bind(id)
        .execute(&app.db)
        .await?;
    if r.rows_affected() == 0 {
        return Err(AppError::not_found("规则"));
    }
    app.engine.bump();
    Ok(ok())
}

#[derive(Deserialize, Default)]
pub struct AlarmQuery {
    /// `1` = only not-yet-cleared
    active: Option<i64>,
    level: Option<String>,
    page: Option<i64>,
    size: Option<i64>,
}

#[derive(serde::Serialize)]
pub struct Page {
    total: i64,
    items: Vec<Json>,
}

const ALARM_SELECT: &str = "SELECT a.*, p.name AS point_name, g.name AS group_name, d.name AS device_name \
 FROM alarm a JOIN point p ON p.id = a.point_id JOIN point_group g ON g.id = p.group_id JOIN device d ON d.id = g.device_id";

fn alarm_json(r: &sqlx::sqlite::SqliteRow) -> Result<Json, AppError> {
    let value: Option<String> = r.try_get("value")?;
    Ok(json!({
        "id": r.try_get::<i64,_>("id")?,
        "ruleId": r.try_get::<i64,_>("rule_id")?,
        "pointId": r.try_get::<i64,_>("point_id")?,
        "pointName": r.try_get::<String,_>("point_name")?,
        "groupName": r.try_get::<String,_>("group_name")?,
        "deviceName": r.try_get::<String,_>("device_name")?,
        "level": r.try_get::<String,_>("level")?,
        "message": r.try_get::<String,_>("message")?,
        "value": value.and_then(|v| serde_json::from_str::<Json>(&v).ok()),
        "triggeredAt": r.try_get::<String,_>("triggered_at")?,
        "clearedAt": r.try_get::<Option<String>,_>("cleared_at")?,
        "ackedAt": r.try_get::<Option<String>,_>("acked_at")?,
    }))
}

pub async fn list_alarms(
    State(app): State<AppState>,
    Query(q): Query<AlarmQuery>,
) -> ApiResult<Page> {
    let page = q.page.unwrap_or(1).max(1);
    let size = q.size.unwrap_or(50).clamp(1, 500);
    let mut where_ = String::from("WHERE 1 = 1");
    if q.active == Some(1) {
        where_.push_str(" AND a.cleared_at IS NULL");
    }
    if q.level.is_some() {
        where_.push_str(" AND a.level = ?");
    }
    let mut cnt = sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT COUNT(*) AS n FROM alarm a {where_}"
    )));
    let mut sel = sqlx::query(sqlx::AssertSqlSafe(format!(
        "{ALARM_SELECT} {where_} ORDER BY a.id DESC LIMIT ? OFFSET ?"
    )));
    if let Some(l) = &q.level {
        cnt = cnt.bind(l);
        sel = sel.bind(l);
    }
    let total: i64 = cnt.fetch_one(&app.db).await?.try_get("n")?;
    let rows = if total == 0 {
        vec![]
    } else {
        sel.bind(size)
            .bind((page - 1) * size)
            .fetch_all(&app.db)
            .await?
    };
    let items = rows.iter().map(alarm_json).collect::<Result<_, _>>()?;
    Ok(R::ok(Page { total, items }))
}

pub async fn ack_alarm(
    State(app): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<serde_json::Value> {
    let r = sqlx::query("UPDATE alarm SET acked_at = COALESCE(acked_at, ?) WHERE id = ?")
        .bind(crate::error::now())
        .bind(id)
        .execute(&app.db)
        .await?;
    if r.rows_affected() == 0 {
        return Err(AppError::not_found("告警"));
    }
    Ok(ok())
}
