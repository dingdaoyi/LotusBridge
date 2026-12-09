//! 采集链接：协议列表、设备、采集组、点位。
use crate::error::{now, ok, ApiResult, AppError, R};
use crate::state::AppState;
use axum::extract::{Path, Query, State};
use axum::Json as Body;
use lotus_core::{validate, Device, Group, Point, Rw, Value};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as Json};
use sqlx::Row;

fn cfg_str(s: &str) -> String {
    s.to_string()
}

// ─────────── protocols ───────────

pub async fn protocols(State(app): State<AppState>) -> ApiResult<Vec<Json>> {
    Ok(R::ok(
        app.engine
            .registry()
            .metas()
            .iter()
            .map(|m| json!(m))
            .collect(),
    ))
}

// ─────────── devices ───────────

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceView {
    #[serde(flatten)]
    d: Device,
    status: String,
    reason: Option<String>,
    group_count: i64,
    point_count: i64,
}

fn device_view(app: &AppState, row: &sqlx::sqlite::SqliteRow) -> Result<DeviceView, AppError> {
    let d = lotus_engine::store::device(row)?;
    let (status, reason) = if d.enabled { app.engine.status_of(d.id) } else { ("disabled".into(), None) };
    Ok(DeviceView {
        d,
        status,
        reason: reason.filter(|r| !r.is_empty()),
        group_count: row
            .try_get::<Option<i64>, _>("gc")
            .ok()
            .flatten()
            .unwrap_or(0),
        point_count: row
            .try_get::<Option<i64>, _>("pc")
            .ok()
            .flatten()
            .unwrap_or(0),
    })
}

const DEVICE_SELECT: &str = "SELECT d.*, \
 (SELECT COUNT(*) FROM point_group g WHERE g.device_id = d.id) AS gc, \
 (SELECT COUNT(*) FROM point p JOIN point_group g ON p.group_id = g.id WHERE g.device_id = d.id) AS pc \
 FROM device d";

pub async fn list_devices(State(app): State<AppState>) -> ApiResult<Vec<DeviceView>> {
    let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
        "{DEVICE_SELECT} ORDER BY d.id"
    )))
    .fetch_all(&app.db)
    .await?;
    Ok(R::ok(
        rows.iter()
            .map(|r| device_view(&app, r))
            .collect::<Result<_, _>>()?,
    ))
}

#[derive(Deserialize)]
pub struct CreateDevice {
    pub name: String,
    pub protocol: String,
    #[serde(default = "empty_obj")]
    pub config: Json,
    #[serde(default = "yes")]
    pub enabled: bool,
}
fn empty_obj() -> Json {
    json!({})
}
fn yes() -> bool {
    true
}

fn validate_device(app: &AppState, protocol: &str, config: &Json) -> Result<(), AppError> {
    let meta = app
        .engine
        .protocol(protocol)
        .ok_or_else(|| AppError::bad_request(format!("协议 {protocol:?} 未安装")))?;
    validate(&meta.meta().device_schema, config, "设备配置").map_err(AppError::from)
}

pub async fn create_device(
    State(app): State<AppState>,
    user: crate::auth::User,
    Body(req): Body<CreateDevice>,
) -> ApiResult<DeviceView> {
    if req.name.trim().is_empty() {
        return Err(AppError::bad_request("设备名称不能为空"));
    }
    validate_device(&app, &req.protocol, &req.config)?;
    let row = sqlx::query(
        "INSERT INTO device (name, protocol, config, enabled) VALUES (?, ?, ?, ?) RETURNING *",
    )
    .bind(req.name.trim())
    .bind(&req.protocol)
    .bind(cfg_str(&req.config.to_string()))
    .bind(req.enabled as i64)
    .fetch_one(&app.db)
    .await?;
    tracing::info!(by = %user.name, device = %req.name, protocol = %req.protocol, "device created");
    app.engine.bump();
    let row = sqlx::query(sqlx::AssertSqlSafe(format!(
        "{DEVICE_SELECT} WHERE d.id = ?"
    )))
    .bind(row.try_get::<i64, _>("id")?)
    .fetch_one(&app.db)
    .await?;
    Ok(R::ok(device_view(&app, &row)?))
}

pub async fn get_device(State(app): State<AppState>, Path(id): Path<i64>) -> ApiResult<DeviceView> {
    let row = sqlx::query(sqlx::AssertSqlSafe(format!(
        "{DEVICE_SELECT} WHERE d.id = ?"
    )))
    .bind(id)
    .fetch_optional(&app.db)
    .await?
    .ok_or_else(|| AppError::not_found("设备"))?;
    Ok(R::ok(device_view(&app, &row)?))
}

pub async fn update_device(
    State(app): State<AppState>,
    Path(id): Path<i64>,
    Body(d): Body<Device>,
) -> ApiResult<DeviceView> {
    validate_device(&app, &d.protocol, &d.config)?;
    let r = sqlx::query("UPDATE device SET name = ?, protocol = ?, config = ?, enabled = ?, updated_at = ? WHERE id = ?")
        .bind(d.name.trim())
        .bind(&d.protocol)
        .bind(cfg_str(&d.config.to_string()))
        .bind(d.enabled as i64)
        .bind(now())
        .bind(id)
        .execute(&app.db)
        .await?;
    if r.rows_affected() == 0 {
        return Err(AppError::not_found("设备"));
    }
    app.engine.bump();
    get_device(State(app), Path(id)).await
}

pub async fn delete_device(
    State(app): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<serde_json::Value> {
    let r = sqlx::query("DELETE FROM device WHERE id = ?")
        .bind(id)
        .execute(&app.db)
        .await?;
    if r.rows_affected() == 0 {
        return Err(AppError::not_found("设备"));
    }
    app.engine.set_status(id, "removed", None);
    app.engine.bump();
    Ok(ok())
}

pub async fn device_status(State(app): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json> {
    let (state, reason) = app.engine.status_of(id);
    Ok(R::ok(
        json!({"deviceId": id, "state": state, "reason": reason}),
    ))
}

#[derive(Deserialize)]
pub struct TestReq {
    pub protocol: String,
    #[serde(default = "empty_obj")]
    pub config: Json,
}

/// Connect and ping before the user saves a device.
pub async fn test_device(State(app): State<AppState>, Body(req): Body<TestReq>) -> ApiResult<Json> {
    let proto = app
        .engine
        .protocol(&req.protocol)
        .ok_or_else(|| AppError::bad_request(format!("协议 {:?} 未安装", req.protocol)))?;
    let dev = Device {
        id: 0,
        name: "test".into(),
        protocol: req.protocol.clone(),
        config: req.config,
        enabled: true,
    };
    let sess = proto.open(&dev).await?;
    sess.ping().await?;
    Ok(R::ok(json!({"ok": true})))
}

// ─────────── groups ───────────

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupView {
    #[serde(flatten)]
    g: Group,
    point_count: i64,
}

const GROUP_SELECT: &str =
    "SELECT g.*, (SELECT COUNT(*) FROM point p WHERE p.group_id = g.id) AS pc FROM point_group g";

fn group_view(row: &sqlx::sqlite::SqliteRow) -> Result<GroupView, AppError> {
    Ok(GroupView {
        g: lotus_engine::store::group(row)?,
        point_count: row
            .try_get::<Option<i64>, _>("pc")
            .ok()
            .flatten()
            .unwrap_or(0),
    })
}

#[derive(Deserialize, Default)]
pub struct GroupQuery {
    #[serde(rename = "deviceId")]
    device_id: Option<i64>,
}

pub async fn list_groups(
    State(app): State<AppState>,
    Query(q): Query<GroupQuery>,
) -> ApiResult<Vec<GroupView>> {
    let rows = match q.device_id {
        Some(d) => {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "{GROUP_SELECT} WHERE g.device_id = ? ORDER BY g.id"
            )))
            .bind(d)
            .fetch_all(&app.db)
            .await?
        }
        None => {
            sqlx::query(sqlx::AssertSqlSafe(format!("{GROUP_SELECT} ORDER BY g.id")))
                .fetch_all(&app.db)
                .await?
        }
    };
    Ok(R::ok(
        rows.iter().map(group_view).collect::<Result<_, _>>()?,
    ))
}

#[derive(Deserialize)]
pub struct CreateGroup {
    #[serde(rename = "deviceId")]
    pub device_id: i64,
    pub name: String,
    #[serde(rename = "intervalMs", default = "d_interval")]
    pub interval_ms: i64,
    #[serde(rename = "timeoutMs", default = "d_timeout")]
    pub timeout_ms: i64,
    #[serde(default = "yes")]
    pub enabled: bool,
}
fn d_interval() -> i64 {
    5000
}
fn d_timeout() -> i64 {
    3000
}

pub async fn create_group(
    State(app): State<AppState>,
    Body(req): Body<CreateGroup>,
) -> ApiResult<GroupView> {
    if req.name.trim().is_empty() {
        return Err(AppError::bad_request("采集组名称不能为空"));
    }
    if req.interval_ms < 100 || req.timeout_ms < 100 {
        return Err(AppError::bad_request("采集间隔和超时不能小于 100ms"));
    }
    lotus_engine::store::device_by_id(&app.db, req.device_id)
        .await?
        .ok_or_else(|| AppError::not_found("设备"))?;
    let row = sqlx::query("INSERT INTO point_group (device_id, name, interval_ms, timeout_ms, enabled) VALUES (?, ?, ?, ?, ?) RETURNING *")
        .bind(req.device_id)
        .bind(req.name.trim())
        .bind(req.interval_ms)
        .bind(req.timeout_ms)
        .bind(req.enabled as i64)
        .fetch_one(&app.db)
        .await?;
    app.engine.bump();
    let row = sqlx::query(sqlx::AssertSqlSafe(format!(
        "{GROUP_SELECT} WHERE g.id = ?"
    )))
    .bind(row.try_get::<i64, _>("id")?)
    .fetch_one(&app.db)
    .await?;
    Ok(R::ok(group_view(&row)?))
}

pub async fn get_group(State(app): State<AppState>, Path(id): Path<i64>) -> ApiResult<GroupView> {
    let row = sqlx::query(sqlx::AssertSqlSafe(format!(
        "{GROUP_SELECT} WHERE g.id = ?"
    )))
    .bind(id)
    .fetch_optional(&app.db)
    .await?
    .ok_or_else(|| AppError::not_found("采集组"))?;
    Ok(R::ok(group_view(&row)?))
}

pub async fn update_group(
    State(app): State<AppState>,
    Path(id): Path<i64>,
    Body(g): Body<Group>,
) -> ApiResult<GroupView> {
    if g.interval_ms < 100 || g.timeout_ms < 100 {
        return Err(AppError::bad_request("采集间隔和超时不能小于 100ms"));
    }
    let r = sqlx::query("UPDATE point_group SET device_id = ?, name = ?, interval_ms = ?, timeout_ms = ?, enabled = ? WHERE id = ?")
        .bind(g.device_id)
        .bind(g.name.trim())
        .bind(g.interval_ms)
        .bind(g.timeout_ms)
        .bind(g.enabled as i64)
        .bind(id)
        .execute(&app.db)
        .await?;
    if r.rows_affected() == 0 {
        return Err(AppError::not_found("采集组"));
    }
    app.engine.bump();
    get_group(State(app), Path(id)).await
}

pub async fn delete_group(
    State(app): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<serde_json::Value> {
    let r = sqlx::query("DELETE FROM point_group WHERE id = ?")
        .bind(id)
        .execute(&app.db)
        .await?;
    if r.rows_affected() == 0 {
        return Err(AppError::not_found("采集组"));
    }
    app.engine.bump();
    Ok(ok())
}

/// Cached snapshot of every point in a group — never touches the device.
pub async fn group_values(
    State(app): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<Vec<Json>> {
    let pts = lotus_engine::store::points_of_group(&app.db, id).await?;
    Ok(R::ok(pts.iter().map(|p| sample_json(&app, p.id)).collect()))
}

fn sample_json(app: &AppState, point_id: i64) -> Json {
    match app.engine.cache().get(point_id) {
        Some(s) => json!({"pointId": point_id, "value": s.value, "error": s.error, "ts": s.ts}),
        None => json!({"pointId": point_id}),
    }
}

// ─────────── points ───────────

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PointView {
    #[serde(flatten)]
    p: Point,
    #[serde(skip_serializing_if = "Option::is_none")]
    value: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ts: Option<chrono::DateTime<chrono::Utc>>,
}

fn point_view(app: &AppState, row: &sqlx::sqlite::SqliteRow) -> Result<PointView, AppError> {
    let p = lotus_engine::store::point(row)?;
    let c = app.engine.cache().get(p.id);
    Ok(PointView {
        p,
        value: c.as_ref().and_then(|s| s.value.clone()),
        error: c.as_ref().and_then(|s| s.error.clone()),
        ts: c.as_ref().map(|s| s.ts),
    })
}

#[derive(Deserialize, Default)]
pub struct PointQuery {
    #[serde(rename = "groupId")]
    group_id: Option<i64>,
    #[serde(default)]
    q: Option<String>,
    #[serde(default)]
    page: Option<i64>,
    #[serde(default)]
    size: Option<i64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Page<T> {
    total: i64,
    items: Vec<T>,
}

pub async fn list_points(
    State(app): State<AppState>,
    Query(q): Query<PointQuery>,
) -> ApiResult<Page<PointView>> {
    let page = q.page.unwrap_or(1).max(1);
    let size = q.size.unwrap_or(50).clamp(1, 500);
    let mut where_ = String::from("WHERE 1 = 1");
    if q.group_id.is_some() {
        where_.push_str(" AND group_id = ?");
    }
    if q.q.is_some() {
        where_.push_str(" AND (name LIKE ? OR address LIKE ?)");
    }
    let mut cnt = sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT COUNT(*) AS n FROM point {where_}"
    )));
    let mut sel = sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT * FROM point {where_} ORDER BY id LIMIT ? OFFSET ?"
    )));
    if let Some(g) = q.group_id {
        cnt = cnt.bind(g);
        sel = sel.bind(g);
    }
    if let Some(s) = &q.q {
        let like = format!("%{}%", s.trim());
        cnt = cnt.bind(&like).bind(&like);
        sel = sel
            .bind(&like)
            .bind(&like)
            .bind(size)
            .bind((page - 1) * size);
    } else {
        sel = sel.bind(size).bind((page - 1) * size);
    }
    let total: i64 = cnt.fetch_one(&app.db).await?.try_get("n")?;
    let rows = if total == 0 {
        vec![]
    } else {
        sel.fetch_all(&app.db).await?
    };
    let items = rows
        .iter()
        .map(|r| point_view(&app, r))
        .collect::<Result<_, _>>()?;
    Ok(R::ok(Page { total, items }))
}

/// Look up the protocol of the device a group belongs to (for schema validation).
async fn protocol_of_group(app: &AppState, group_id: i64) -> Result<String, AppError> {
    let g = lotus_engine::store::group_by_id(&app.db, group_id)
        .await?
        .ok_or_else(|| AppError::not_found("采集组"))?;
    let d = lotus_engine::store::device_by_id(&app.db, g.device_id)
        .await?
        .ok_or_else(|| AppError::not_found("设备"))?;
    Ok(d.protocol)
}

fn parse_rw(s: &str) -> Result<Rw, AppError> {
    match s {
        "r" => Ok(Rw::R),
        "w" => Ok(Rw::W),
        "rw" => Ok(Rw::Rw),
        _ => Err(AppError::bad_request(format!("属性 {s:?} 应为 r / w / rw"))),
    }
}

fn validate_point(
    app: &AppState,
    protocol: &str,
    name: &str,
    address: &str,
    rw: &str,
    decode: &Json,
) -> Result<Rw, AppError> {
    if name.trim().is_empty() || address.trim().is_empty() {
        return Err(AppError::bad_request("点位名称和地址不能为空"));
    }
    let rw = parse_rw(rw)?;
    let meta = app
        .engine
        .protocol(protocol)
        .ok_or_else(|| AppError::bad_request(format!("协议 {protocol:?} 未安装")))?;
    validate(&meta.meta().decode_schema, decode, "点位配置").map_err(AppError::from)?;
    Ok(rw)
}

#[derive(Deserialize)]
pub struct PointBody {
    pub name: String,
    pub address: String,
    #[serde(default = "d_rw")]
    pub rw: String,
    #[serde(default = "empty_obj")]
    pub decode: Json,
    pub unit: Option<String>,
    pub description: Option<String>,
    #[serde(rename = "groupId")]
    group_id: Option<i64>,
}
fn d_rw() -> String {
    "r".into()
}

#[derive(Deserialize)]
pub struct BatchBody {
    #[serde(rename = "groupId")]
    group_id: i64,
    points: Vec<PointBody>,
}

async fn insert_point(app: &AppState, group_id: i64, b: &PointBody) -> Result<(), AppError> {
    let protocol = protocol_of_group(app, group_id).await?;
    let rw = validate_point(app, &protocol, &b.name, &b.address, &b.rw, &b.decode)?;
    sqlx::query("INSERT INTO point (group_id, name, address, rw, decode, unit, description) VALUES (?, ?, ?, ?, ?, ?, ?)")
        .bind(group_id)
        .bind(b.name.trim())
        .bind(b.address.trim())
        .bind(rw_str(rw))
        .bind(cfg_str(&b.decode.to_string()))
        .bind(b.unit.as_deref().filter(|s| !s.is_empty()))
        .bind(b.description.as_deref().filter(|s| !s.is_empty()))
        .execute(&app.db)
        .await?;
    Ok(())
}

fn rw_str(rw: Rw) -> &'static str {
    match rw {
        Rw::R => "r",
        Rw::W => "w",
        Rw::Rw => "rw",
    }
}

pub async fn create_point(
    State(app): State<AppState>,
    Body(b): Body<PointBody>,
) -> ApiResult<PointView> {
    let group_id = b
        .group_id
        .ok_or_else(|| AppError::bad_request("缺少 groupId"))?;
    insert_point(&app, group_id, &b).await?;
    app.engine.bump();
    let row = sqlx::query("SELECT * FROM point WHERE group_id = ? AND address = ?")
        .bind(group_id)
        .bind(b.address.trim())
        .fetch_one(&app.db)
        .await?;
    Ok(R::ok(point_view(&app, &row)?))
}

/// 行内表格批量录入（「新增点位」弹窗）。All-or-nothing.
pub async fn create_points_batch(
    State(app): State<AppState>,
    Body(req): Body<BatchBody>,
) -> ApiResult<serde_json::Value> {
    if req.points.is_empty() {
        return Err(AppError::bad_request("没有点位"));
    }
    let mut tx = app.db.begin().await?;
    for b in &req.points {
        let protocol = {
            let g = lotus_engine::store::group_by_id(&app.db, req.group_id)
                .await?
                .ok_or_else(|| AppError::not_found("采集组"))?;
            lotus_engine::store::device_by_id(&app.db, g.device_id)
                .await?
                .ok_or_else(|| AppError::not_found("设备"))?
                .protocol
        };
        let rw = validate_point(&app, &protocol, &b.name, &b.address, &b.rw, &b.decode)?;
        sqlx::query("INSERT INTO point (group_id, name, address, rw, decode, unit, description) VALUES (?, ?, ?, ?, ?, ?, ?)")
            .bind(req.group_id)
            .bind(b.name.trim())
            .bind(b.address.trim())
            .bind(rw_str(rw))
            .bind(cfg_str(&b.decode.to_string()))
            .bind(b.unit.as_deref().filter(|s| !s.is_empty()))
            .bind(b.description.as_deref().filter(|s| !s.is_empty()))
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    app.engine.bump();
    Ok(R::ok(json!({"created": req.points.len()})))
}

pub async fn get_point(State(app): State<AppState>, Path(id): Path<i64>) -> ApiResult<PointView> {
    let row = sqlx::query("SELECT * FROM point WHERE id = ?")
        .bind(id)
        .fetch_optional(&app.db)
        .await?
        .ok_or_else(|| AppError::not_found("点位"))?;
    Ok(R::ok(point_view(&app, &row)?))
}

/// Recent samples of a point, oldest first. In-memory ring (lost on restart); long-term
/// history is a north sink's job.
#[derive(Deserialize)]
pub struct HistoryQuery {
    #[serde(default = "default_limit")]
    pub limit: usize,
}
fn default_limit() -> usize {
    500
}

pub async fn point_history(State(app): State<AppState>, Path(id): Path<i64>, Query(q): Query<HistoryQuery>) -> ApiResult<Json> {
    let samples: Vec<Json> = app
        .engine
        .cache
        .history(id, q.limit.clamp(1, lotus_engine::cache::HISTORY_CAP))
        .into_iter()
        .map(|s| json!({ "ts": s.ts, "value": s.value, "error": s.error }))
        .collect();
    Ok(R::ok(json!({ "pointId": id, "samples": samples })))
}

pub async fn update_point(
    State(app): State<AppState>,
    Path(id): Path<i64>,
    Body(b): Body<PointBody>,
) -> ApiResult<PointView> {
    let existing = lotus_engine::store::point_by_id(&app.db, id)
        .await?
        .ok_or_else(|| AppError::not_found("点位"))?;
    let group_id = b.group_id.unwrap_or(existing.group_id);
    let protocol = protocol_of_group(&app, group_id).await?;
    let rw = validate_point(&app, &protocol, &b.name, &b.address, &b.rw, &b.decode)?;
    sqlx::query("UPDATE point SET group_id = ?, name = ?, address = ?, rw = ?, decode = ?, unit = ?, description = ? WHERE id = ?")
        .bind(group_id)
        .bind(b.name.trim())
        .bind(b.address.trim())
        .bind(rw_str(rw))
        .bind(cfg_str(&b.decode.to_string()))
        .bind(b.unit.as_deref().filter(|s| !s.is_empty()))
        .bind(b.description.as_deref().filter(|s| !s.is_empty()))
        .bind(id)
        .execute(&app.db)
        .await?;
    app.engine.bump();
    get_point(State(app), Path(id)).await
}

pub async fn delete_point(
    State(app): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<serde_json::Value> {
    let r = sqlx::query("DELETE FROM point WHERE id = ?")
        .bind(id)
        .execute(&app.db)
        .await?;
    if r.rows_affected() == 0 {
        return Err(AppError::not_found("点位"));
    }
    app.engine.bump();
    Ok(ok())
}

/// Fresh from cache within `interval*2 + 1s`, otherwise a one-shot read of the device.
pub async fn point_value(State(app): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json> {
    let p = lotus_engine::store::point_by_id(&app.db, id)
        .await?
        .ok_or_else(|| AppError::not_found("点位"))?;
    let g = lotus_engine::store::group_by_id(&app.db, p.group_id)
        .await?
        .ok_or_else(|| AppError::not_found("采集组"))?;
    let ttl = std::time::Duration::from_millis((g.interval_ms * 2 + 1000) as u64);
    let s = match app.engine.cache().fresh(id, ttl) {
        Some(s) => s,
        None => {
            let d = lotus_engine::store::device_by_id(&app.db, g.device_id)
                .await?
                .ok_or_else(|| AppError::not_found("设备"))?;
            app.engine.read_once(&p, &d).await
        }
    };
    if s.value.is_none() {
        return Err(AppError::bad_request(
            s.error.unwrap_or_else(|| "读取失败".into()),
        ));
    }
    Ok(R::ok(json!({"pointId": id, "value": s.value, "ts": s.ts})))
}

#[derive(Deserialize)]
pub struct WriteBody {
    value: Value,
}

pub async fn write_point(
    State(app): State<AppState>,
    Path(id): Path<i64>,
    Body(body): Body<WriteBody>,
) -> ApiResult<Json> {
    let p = lotus_engine::store::point_by_id(&app.db, id)
        .await?
        .ok_or_else(|| AppError::not_found("点位"))?;
    if !p.rw.write() {
        return Err(AppError::bad_request("点位为只读"));
    }
    let g = lotus_engine::store::group_by_id(&app.db, p.group_id)
        .await?
        .ok_or_else(|| AppError::not_found("采集组"))?;
    let d = lotus_engine::store::device_by_id(&app.db, g.device_id)
        .await?
        .ok_or_else(|| AppError::not_found("设备"))?;
    let v = app.engine.write(&p, &d, body.value).await?;
    Ok(R::ok(json!({"pointId": id, "value": v})))
}
