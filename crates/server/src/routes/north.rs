//! 北向应用（sink）与安装插件（plugin）。
use crate::error::{ok, ApiResult, AppError, R};
use crate::state::AppState;
use axum::extract::{Path, State};
use axum::Json as Body;
use lotus_drivers::{exec::ExecProtocol, sinks};
use serde::Deserialize;
use serde_json::{json, Value as Json};
use sqlx::Row;

fn cfg_str(s: &str) -> String {
    s.to_string()
}

pub async fn sink_kinds() -> ApiResult<Vec<Json>> {
    Ok(R::ok(sinks::sink_kinds()))
}

// ─────────── sinks ───────────

const SINK_SELECT: &str = "SELECT s.*, (SELECT GROUP_CONCAT(group_id) FROM sink_group WHERE sink_id = s.id) AS groups FROM sink s";

fn sink_json(r: &sqlx::sqlite::SqliteRow) -> Result<Json, AppError> {
    let config: String = r.try_get("config")?;
    let groups: Option<String> = r.try_get("groups")?;
    Ok(json!({
        "id": r.try_get::<i64,_>("id")?,
        "name": r.try_get::<String,_>("name")?,
        "kind": r.try_get::<String,_>("kind")?,
        "config": serde_json::from_str::<Json>(&config).unwrap_or(Json::Null),
        "enabled": r.try_get::<i64,_>("enabled")? != 0,
        "groupIds": groups.unwrap_or_default().split(',').filter_map(|s| s.trim().parse::<i64>().ok()).collect::<Vec<i64>>(),
    }))
}

async fn sink_by_id(app: &AppState, id: i64) -> Result<Json, AppError> {
    let r = sqlx::query(sqlx::AssertSqlSafe(format!("{SINK_SELECT} WHERE s.id = ?")))
        .bind(id)
        .fetch_optional(&app.db)
        .await?
        .ok_or_else(|| AppError::not_found("北向应用"))?;
    sink_json(&r)
}

/// Validate `kind` + `config` shape without connecting: kind must be known, plugin ids must exist.
async fn validate_sink(app: &AppState, kind: &str, config: &Json) -> Result<(), AppError> {
    match kind {
        "plugin" => {
            let pid = config
                .get("pluginId")
                .and_then(Json::as_i64)
                .ok_or_else(|| AppError::bad_request("插件北向需要 pluginId"))?;
            let ok: Option<i64> =
                sqlx::query_scalar("SELECT id FROM plugin WHERE id = ? AND kind = 'sink'")
                    .bind(pid)
                    .fetch_optional(&app.db)
                    .await?;
            if ok.is_none() {
                return Err(AppError::bad_request("插件不存在或不是北向类型"));
            }
        }
        k if sinks::sink_kinds().iter().any(|s| s["kind"] == k) => {
            let schema = &sinks::sink_kinds()
                .into_iter()
                .find(|s| s["kind"] == k)
                .unwrap()["schema"];
            lotus_core::validate(schema, config, "北向配置").map_err(AppError::from)?;
        }
        other => return Err(AppError::bad_request(format!("未知的北向类型 {other:?}"))),
    }
    Ok(())
}

/// Resolve a `plugin` sink to an `exec` config the driver can build.
async fn resolve_sink_config(
    app: &AppState,
    kind: &str,
    config: &Json,
) -> Result<(String, Json), AppError> {
    if kind != "plugin" {
        return Ok((kind.to_string(), config.clone()));
    }
    let pid = config.get("pluginId").and_then(Json::as_i64).unwrap_or(0);
    let cmd: Option<String> =
        sqlx::query_scalar("SELECT command FROM plugin WHERE id = ? AND kind = 'sink'")
            .bind(pid)
            .fetch_optional(&app.db)
            .await?;
    let mut c = json!({"command": cmd.ok_or_else(|| AppError::bad_request("插件不存在"))?});
    if let Some(t) = config.get("timeoutMs") {
        c["timeoutMs"] = t.clone();
    }
    Ok(("exec".into(), c))
}

pub async fn list_sinks(State(app): State<AppState>) -> ApiResult<Vec<Json>> {
    let rows = sqlx::query(sqlx::AssertSqlSafe(format!("{SINK_SELECT} ORDER BY s.id")))
        .fetch_all(&app.db)
        .await?;
    Ok(R::ok(rows.iter().map(sink_json).collect::<Result<_, _>>()?))
}

#[derive(Deserialize)]
pub struct CreateSink {
    pub name: String,
    pub kind: String,
    #[serde(default = "empty_obj")]
    pub config: Json,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(rename = "groupIds", default)]
    pub group_ids: Vec<i64>,
}
fn empty_obj() -> Json {
    json!({})
}
fn yes() -> bool {
    true
}

pub async fn create_sink(
    State(app): State<AppState>,
    Body(req): Body<CreateSink>,
) -> ApiResult<Json> {
    if req.name.trim().is_empty() {
        return Err(AppError::bad_request("名称不能为空"));
    }
    validate_sink(&app, &req.kind, &req.config).await?;
    let mut tx = app.db.begin().await?;
    let id: i64 = sqlx::query(
        "INSERT INTO sink (name, kind, config, enabled) VALUES (?, ?, ?, ?) RETURNING id",
    )
    .bind(req.name.trim())
    .bind(&req.kind)
    .bind(cfg_str(&req.config.to_string()))
    .bind(req.enabled as i64)
    .fetch_one(&mut *tx)
    .await?
    .try_get("id")?;
    for g in &req.group_ids {
        sqlx::query("INSERT OR IGNORE INTO sink_group (sink_id, group_id) VALUES (?, ?)")
            .bind(id)
            .bind(g)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    app.engine.bump();
    Ok(R::ok(sink_by_id(&app, id).await?))
}

pub async fn get_sink(State(app): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json> {
    Ok(R::ok(sink_by_id(&app, id).await?))
}

pub async fn update_sink(
    State(app): State<AppState>,
    Path(id): Path<i64>,
    Body(req): Body<CreateSink>,
) -> ApiResult<Json> {
    validate_sink(&app, &req.kind, &req.config).await?;
    let r = sqlx::query("UPDATE sink SET name = ?, kind = ?, config = ?, enabled = ? WHERE id = ?")
        .bind(req.name.trim())
        .bind(&req.kind)
        .bind(cfg_str(&req.config.to_string()))
        .bind(req.enabled as i64)
        .bind(id)
        .execute(&app.db)
        .await?;
    if r.rows_affected() == 0 {
        return Err(AppError::not_found("北向应用"));
    }
    if !req.group_ids.is_empty() {
        set_sink_groups_inner(&app, id, &req.group_ids).await?;
    }
    app.engine.bump();
    Ok(R::ok(sink_by_id(&app, id).await?))
}

pub async fn delete_sink(
    State(app): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<serde_json::Value> {
    let r = sqlx::query("DELETE FROM sink WHERE id = ?")
        .bind(id)
        .execute(&app.db)
        .await?;
    if r.rows_affected() == 0 {
        return Err(AppError::not_found("北向应用"));
    }
    app.engine.bump();
    Ok(ok())
}

pub async fn sink_groups(State(app): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json> {
    let ids: Vec<i64> = sqlx::query_scalar("SELECT group_id FROM sink_group WHERE sink_id = ?")
        .bind(id)
        .fetch_all(&app.db)
        .await?;
    Ok(R::ok(json!({"sinkId": id, "groupIds": ids})))
}

#[derive(Deserialize)]
pub struct GroupsBody {
    #[serde(rename = "groupIds")]
    group_ids: Vec<i64>,
}

async fn set_sink_groups_inner(app: &AppState, id: i64, ids: &[i64]) -> Result<(), AppError> {
    let mut tx = app.db.begin().await?;
    sqlx::query("DELETE FROM sink_group WHERE sink_id = ?")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    for g in ids {
        sqlx::query("INSERT OR IGNORE INTO sink_group (sink_id, group_id) VALUES (?, ?)")
            .bind(id)
            .bind(g)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(())
}

pub async fn set_sink_groups(
    State(app): State<AppState>,
    Path(id): Path<i64>,
    Body(body): Body<GroupsBody>,
) -> ApiResult<serde_json::Value> {
    if sqlx::query_scalar::<_, i64>("SELECT id FROM sink WHERE id = ?")
        .bind(id)
        .fetch_optional(&app.db)
        .await?
        .is_none()
    {
        return Err(AppError::not_found("北向应用"));
    }
    set_sink_groups_inner(&app, id, &body.group_ids).await?;
    app.engine.bump();
    Ok(ok())
}

#[derive(Deserialize)]
pub struct TestSink {
    pub kind: String,
    #[serde(default = "empty_obj")]
    pub config: Json,
}

/// Build the sink (connects if needed) and tear it down.
pub async fn test_sink(State(app): State<AppState>, Body(req): Body<TestSink>) -> ApiResult<Json> {
    validate_sink(&app, &req.kind, &req.config).await?;
    let (kind, config) = resolve_sink_config(&app, &req.kind, &req.config).await?;
    let s = sinks::build_sink(&kind, &config).await?;
    s.close().await;
    Ok(R::ok(json!({"ok": true})))
}

// ─────────── plugins ───────────

fn plugin_json(r: &sqlx::sqlite::SqliteRow) -> Result<Json, AppError> {
    let manifest: String = r.try_get("manifest")?;
    Ok(json!({
        "id": r.try_get::<i64,_>("id")?,
        "name": r.try_get::<String,_>("name")?,
        "kind": r.try_get::<String,_>("kind")?,
        "command": r.try_get::<String,_>("command")?,
        "manifest": serde_json::from_str::<Json>(&manifest).unwrap_or(Json::Null),
        "enabled": r.try_get::<i64,_>("enabled")? != 0,
    }))
}

async fn plugin_by_id(app: &AppState, id: i64) -> Result<Json, AppError> {
    let r = sqlx::query("SELECT * FROM plugin WHERE id = ?")
        .bind(id)
        .fetch_optional(&app.db)
        .await?
        .ok_or_else(|| AppError::not_found("插件"))?;
    plugin_json(&r)
}

pub async fn list_plugins(State(app): State<AppState>) -> ApiResult<Vec<Json>> {
    let rows = sqlx::query("SELECT * FROM plugin ORDER BY id")
        .fetch_all(&app.db)
        .await?;
    let mut out = vec![];
    for r in &rows {
        let mut j = plugin_json(r)?;
        // live status: is the plugin registered right now?
        j["registered"] = json!(app
            .engine
            .protocol(j["name"].as_str().unwrap_or(""))
            .is_some());
        out.push(j);
    }
    Ok(R::ok(out))
}

#[derive(Deserialize)]
pub struct CreatePlugin {
    pub name: String,
    pub kind: String,
    pub command: String,
    #[serde(default = "yes")]
    pub enabled: bool,
}

pub async fn create_plugin(
    State(app): State<AppState>,
    user: crate::auth::User,
    Body(req): Body<CreatePlugin>,
) -> ApiResult<Json> {
    if !matches!(req.kind.as_str(), "protocol" | "sink") {
        return Err(AppError::bad_request("kind 应为 protocol 或 sink"));
    }
    if !req
        .name
        .trim()
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        || req.name.trim().is_empty()
    {
        return Err(AppError::bad_request("插件名只能含字母数字、-、_"));
    }
    let manifest = ExecProtocol::describe(&req.command)
        .await
        .map_err(AppError::from)?;
    let id: i64 = sqlx::query("INSERT INTO plugin (name, kind, command, manifest, enabled) VALUES (?, ?, ?, ?, ?) RETURNING id")
        .bind(req.name.trim())
        .bind(&req.kind)
        .bind(req.command.trim())
        .bind(serde_json::to_string(&manifest).unwrap_or_default())
        .bind(req.enabled as i64)
        .fetch_one(&app.db)
        .await?
        .try_get("id")?;
    tracing::info!(by = %user.name, plugin = %req.name, "plugin installed");
    crate::registry::rebuild(&app).await?;
    Ok(R::ok(plugin_by_id(&app, id).await?))
}

/// 安装脚本：写入 `plugins/<filename>`，命令为 `python3 plugins/<filename>`（.sh 用 sh）。
#[derive(Deserialize)]
pub struct UploadPlugin {
    pub name: String,
    pub kind: String,
    pub filename: String,
    pub content: String,
}

pub async fn upload_plugin(State(app): State<AppState>, user: crate::auth::User, Body(req): Body<UploadPlugin>) -> ApiResult<Json> {
    let fname = req.filename.trim();
    let safe = !fname.is_empty() && fname.len() < 120 && !fname.contains(['/', '\\']) && !fname.starts_with('.');
    let ext_ok = fname.ends_with(".py") || fname.ends_with(".sh");
    if !safe || !ext_ok {
        return Err(AppError::bad_request("文件名只能含 .py / .sh 且不能有路径"));
    }
    if req.content.trim().is_empty() {
        return Err(AppError::bad_request("文件内容为空"));
    }
    let dir = std::path::Path::new("plugins");
    std::fs::create_dir_all(dir).map_err(AppError::internal)?;
    let path = dir.join(fname);
    std::fs::write(&path, &req.content).map_err(|e| AppError::internal(format!("写入 {} 失败: {e}", path.display())))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if fname.ends_with(".sh") {
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755));
        }
    }
    let cmd = if fname.ends_with(".sh") { format!("sh {}", path.display()) } else { format!("python3 {}", path.display()) };
    tracing::info!(by = %user.name, file = %path.display(), "plugin uploaded");
    create_plugin(State(app), user, Body(CreatePlugin { name: req.name, kind: req.kind, command: cmd, enabled: true })).await
}

#[derive(Deserialize)]
pub struct UpdatePlugin {
    pub command: Option<String>,
    pub enabled: Option<bool>,
}

pub async fn get_plugin(State(app): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json> {
    Ok(R::ok(plugin_by_id(&app, id).await?))
}

pub async fn update_plugin(
    State(app): State<AppState>,
    Path(id): Path<i64>,
    Body(req): Body<UpdatePlugin>,
) -> ApiResult<Json> {
    let cur = plugin_by_id(&app, id).await?;
    if let Some(cmd) = &req.command {
        let manifest = ExecProtocol::describe(cmd).await.map_err(AppError::from)?;
        sqlx::query("UPDATE plugin SET command = ?, manifest = ? WHERE id = ?")
            .bind(cmd.trim())
            .bind(serde_json::to_string(&manifest).unwrap_or_default())
            .bind(id)
            .execute(&app.db)
            .await?;
    }
    if let Some(e) = req.enabled {
        sqlx::query("UPDATE plugin SET enabled = ? WHERE id = ?")
            .bind(e as i64)
            .bind(id)
            .execute(&app.db)
            .await?;
    }
    let _ = cur;
    crate::registry::rebuild(&app).await?;
    Ok(R::ok(plugin_by_id(&app, id).await?))
}

pub async fn delete_plugin(
    State(app): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<serde_json::Value> {
    let r = sqlx::query("DELETE FROM plugin WHERE id = ?")
        .bind(id)
        .execute(&app.db)
        .await?;
    if r.rows_affected() == 0 {
        return Err(AppError::not_found("插件"));
    }
    crate::registry::rebuild(&app).await?;
    Ok(ok())
}

/// Re-run `describe` on the stored command and report the manifest.
pub async fn test_plugin(State(app): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json> {
    let p = plugin_by_id(&app, id).await?;
    let cmd = p["command"].as_str().unwrap_or_default().to_string();
    let manifest = ExecProtocol::describe(&cmd).await.map_err(AppError::from)?;
    sqlx::query("UPDATE plugin SET manifest = ? WHERE id = ?")
        .bind(serde_json::to_string(&manifest).unwrap_or_default())
        .bind(id)
        .execute(&app.db)
        .await?;
    Ok(R::ok(json!({"ok": true, "manifest": manifest})))
}
