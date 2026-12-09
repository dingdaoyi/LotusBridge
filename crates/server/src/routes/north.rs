//! 转发应用（sink）与安装插件（plugin）。
use crate::error::{ok, ApiResult, AppError, R};
use crate::state::AppState;
use axum::extract::{Path, Query, State};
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
        .ok_or_else(|| AppError::not_found("转发应用"))?;
    sink_json(&r)
}

/// Validate `kind` + `config` shape without connecting: kind must be known, plugin ids must exist.
async fn validate_sink(app: &AppState, kind: &str, config: &Json) -> Result<(), AppError> {
    match kind {
        "plugin" => {
            let pid = config
                .get("pluginId")
                .and_then(Json::as_i64)
                .ok_or_else(|| AppError::bad_request("插件转发需要 pluginId"))?;
            let row: Option<(i64, String)> = sqlx::query_as(
                "SELECT id, manifest FROM plugin WHERE id = ? AND kind = 'sink'",
            )
            .bind(pid)
            .fetch_optional(&app.db)
            .await?;
            let Some((_, manifest)) = row else {
                return Err(AppError::bad_request("插件不存在或不是转发类型"));
            };
            // everything besides pluginId/timeoutMs is the plugin's own parameters (account, url, …),
            // validated against the schema the plugin declares in its manifest
            let schema: Json = serde_json::from_str::<Json>(&manifest).ok().map(|m| m["deviceSchema"].clone()).unwrap_or(json!({}));
            let params = lotus_core::sink_params(config);
            lotus_core::validate(&schema, &params, "插件参数").map_err(AppError::from)?;
        }
        k if sinks::sink_kinds().iter().any(|s| s["kind"] == k) => {
            let schema = &sinks::sink_kinds()
                .into_iter()
                .find(|s| s["kind"] == k)
                .unwrap()["schema"];
            lotus_core::validate(schema, config, "转发配置").map_err(AppError::from)?;
        }
        other => return Err(AppError::bad_request(format!("未知的转发类型 {other:?}"))),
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
    // the app's own parameters go to the plugin as the `open` payload
    c["params"] = lotus_core::sink_params(config);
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
        return Err(AppError::not_found("转发应用"));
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
        return Err(AppError::not_found("转发应用"));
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
        return Err(AppError::not_found("转发应用"));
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

/// What the plugin wrote to stderr, newest last. `name` is the plugin's directory name, so a sink
/// plugin's log is found under the name it was installed with.
pub async fn plugin_logs(State(app): State<AppState>, Path(name): Path<String>, Query(q): Query<LogQuery>) -> ApiResult<Json> {
    let limit = q.limit.unwrap_or(200).clamp(1, lotus_engine::cache::PLUGIN_LOG_CAP);
    Ok(R::ok(json!({ "plugin": name, "lines": app.engine.logs.tail(&name, limit) })))
}

pub async fn clear_plugin_logs(State(app): State<AppState>, Path(name): Path<String>) -> ApiResult<Json> {
    app.engine.logs.clear(&name);
    Ok(ok())
}

#[derive(Deserialize)]
pub struct LogQuery {
    #[serde(default)]
    pub limit: Option<usize>,
}

pub async fn list_plugins(State(app): State<AppState>) -> ApiResult<Vec<Json>> {
    let rows = sqlx::query("SELECT * FROM plugin ORDER BY id")
        .fetch_all(&app.db)
        .await?;
    let mut out = vec![];
    for r in &rows {
        let mut j = plugin_json(r)?;
        // live status: a protocol is registered right now; a north plugin just has to be enabled
        j["registered"] = json!(if j["kind"] == "sink" {
            j["enabled"].as_bool().unwrap_or(false)
        } else {
            app.engine.protocol(j["name"].as_str().unwrap_or("")).is_some()
        });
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
        return Err(AppError::bad_request("kind 应为 protocol（采集协议）或 sink（转发插件）"));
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
    let is_sink = manifest.kind == lotus_core::Kind::Sink;
    if is_sink != (req.kind == "sink") {
        return Err(AppError::bad_request(if is_sink {
            "这是一个转发插件，请按「转发插件」类型安装"
        } else {
            "这是一个采集协议插件，请按「协议」类型安装"
        }));
    }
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
    let cmd = write_plugin_file(fname, &req.content)?;
    tracing::info!(by = %user.name, file = %fname, "plugin uploaded");
    create_plugin(State(app), user, Body(CreatePlugin { name: req.name, kind: req.kind, command: cmd, enabled: true })).await
}

/// Write a script into `plugins/` and return the command that runs it.
fn write_plugin_file(fname: &str, content: &str) -> Result<String, AppError> {
    let safe = !fname.is_empty() && fname.len() < 120 && !fname.contains(['/', '\\']) && !fname.starts_with('.');
    let ext_ok = fname.ends_with(".py") || fname.ends_with(".sh");
    if !safe || !ext_ok {
        return Err(AppError::bad_request("文件名只能含 .py / .sh 且不能有路径"));
    }
    if content.trim().is_empty() {
        return Err(AppError::bad_request("文件内容为空"));
    }
    let dir = std::path::Path::new("plugins");
    std::fs::create_dir_all(dir).map_err(AppError::internal)?;
    let path = dir.join(fname);
    std::fs::write(&path, content).map_err(|e| AppError::internal(format!("写入 {} 失败: {e}", path.display())))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if fname.ends_with(".sh") {
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755));
        }
    }
    Ok(if fname.ends_with(".sh") { format!("sh {}", path.display()) } else { format!("python3 {}", path.display()) })
}

// ─────────── 插件中心：独立仓库里的 index.json ───────────

#[derive(Debug, Clone, serde::Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CenterPlugin {
    pub name: String,
    pub kind: String,
    pub version: String,
    pub label: String,
    pub description: String,
    /// File to download, relative to the index URL's directory.
    pub entry: String,
    #[serde(default)]
    pub installed: bool,
}

#[derive(Deserialize)]
struct CenterIndex {
    plugins: Vec<CenterPlugin>,
}

#[derive(Deserialize)]
pub struct InstallFromCenter {
    pub name: String,
}

fn http_get(url: &str) -> Result<String, AppError> {
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(std::time::Duration::from_secs(20))).build().into();
    let mut resp = agent
        .get(url)
        .call()
        .map_err(|e| AppError::bad_request(format!("请求 {url} 失败: {e}")))?;
    resp.body_mut().read_to_string().map_err(|e| AppError::bad_request(format!("读取 {url} 失败: {e}")))
}

/// The `pluginCenterUrl` setting overrides the config file; empty disables the center.
pub async fn center_url(app: &AppState) -> String {
    sqlx::query_scalar::<_, String>("SELECT value FROM setting WHERE key = 'pluginCenterUrl'")
        .fetch_optional(&app.db)
        .await
        .ok()
        .flatten()
        .filter(|u| !u.trim().is_empty())
        .unwrap_or_else(|| app.cfg.plugin_center_url.clone())
}

pub fn invalidate_center_cache() {
    if let Some(cache) = CENTER_CACHE.get() {
        if let Ok(mut g) = cache.lock() {
            g.0 = std::time::Instant::now() - std::time::Duration::from_secs(3600);
        }
    }
}

static CENTER_CACHE: std::sync::OnceLock<std::sync::Mutex<(std::time::Instant, Vec<CenterPlugin>)>> = std::sync::OnceLock::new();

/// Index cached for 5 min; `installed` is computed per request.
async fn center_index(app: &AppState) -> Result<Vec<CenterPlugin>, AppError> {
    let cache = CENTER_CACHE.get_or_init(|| std::sync::Mutex::new((std::time::Instant::now() - std::time::Duration::from_secs(3600), vec![])));
    let mut list = {
        let g = cache.lock().map_err(|_| AppError::internal("插件中心缓存锁"))?;
        if g.0.elapsed() < std::time::Duration::from_secs(300) { g.1.clone() } else { vec![] }
    };
    if list.is_empty() {
        let url = center_url(app).await;
        if url.trim().is_empty() {
            return Ok(vec![]);
        }
        list = tokio::task::spawn_blocking(move || -> Result<Vec<CenterPlugin>, AppError> {
            let body = http_get(&url)?;
            serde_json::from_str::<CenterIndex>(&body).map(|i| i.plugins).map_err(|e| AppError::bad_request(format!("index.json 解析失败: {e}")))
        })
        .await
        .map_err(AppError::internal)??;
        if let Ok(mut g) = cache.lock() {
            *g = (std::time::Instant::now(), list.clone());
        }
    }
    let installed: std::collections::HashSet<String> =
        sqlx::query_scalar::<_, String>("SELECT name FROM plugin").fetch_all(&app.db).await?.into_iter().collect();
    for p in &mut list {
        p.installed = installed.contains(&p.name);
    }
    Ok(list)
}

pub async fn list_center(State(app): State<AppState>) -> ApiResult<Json> {
    let list = center_index(&app).await?;
    Ok(R::ok(serde_json::to_value(list).map_err(|e| AppError::internal(e.to_string()))?))
}

pub async fn install_from_center(State(app): State<AppState>, user: crate::auth::User, Body(req): Body<InstallFromCenter>) -> ApiResult<Json> {
    let list = center_index(&app).await?;
    let p = list.iter().find(|p| p.name == req.name).ok_or_else(|| AppError::not_found("插件中心里的插件"))?.clone();
    let entry = p.entry.trim().trim_start_matches('/').to_string();
    if entry.is_empty() || entry.contains("..") || entry.contains("://") {
        return Err(AppError::bad_request("插件入口文件不合法"));
    }
    let url = center_url(&app).await;
    let base = url.trim().trim_end_matches("index.json").trim_end_matches('/');
    let url = format!("{base}/{entry}");
    let content = tokio::task::spawn_blocking(move || http_get(&url)).await.map_err(AppError::internal)??;
    let fname = format!("{}.{}", p.name, if entry.ends_with(".sh") { "sh" } else { "py" });
    let cmd = write_plugin_file(&fname, &content)?;
    tracing::info!(by = %user.name, plugin = %p.name, "plugin installed from center");
    create_plugin(State(app), user, Body(CreatePlugin { name: p.name, kind: p.kind, command: cmd, enabled: true })).await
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
