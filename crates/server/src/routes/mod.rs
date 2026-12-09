//! Router assembly. Everything under `/api` returns `R<T>`; `/api/ws` is the event stream;
//! `/` serves the embedded SPA when built with `embed-web`.
pub mod alarm;
pub mod north;
pub mod south;
pub mod system;
pub mod web;
pub mod ws;

use crate::state::AppState;
use axum::routing::{get, post, put};
use axum::{middleware::from_extractor_with_state, Router};

pub fn router(state: AppState) -> Router {
    let public: Router<AppState> = Router::new()
        .route("/auth/login", post(crate::auth::login))
        .route("/auth/password", put(crate::auth::change_password))
        .route(
            "/health",
            get(|| async {
                axum::Json(serde_json::json!({"status":"ok","version":env!("CARGO_PKG_VERSION")}))
            }),
        );

    let protected: Router<AppState> = Router::new()
        .route("/me", get(crate::auth::me))
        // 采集
        .route("/protocols", get(south::protocols))
        .route(
            "/devices",
            get(south::list_devices).post(south::create_device),
        )
        .route("/devices/test", post(south::test_device))
        .route(
            "/devices/{id}",
            get(south::get_device)
                .put(south::update_device)
                .delete(south::delete_device),
        )
        .route("/devices/{id}/status", get(south::device_status))
        .route("/groups", get(south::list_groups).post(south::create_group))
        .route(
            "/groups/{id}",
            get(south::get_group)
                .put(south::update_group)
                .delete(south::delete_group),
        )
        .route("/groups/{id}/values", get(south::group_values))
        .route("/points", get(south::list_points).post(south::create_point))
        .route("/points/batch", post(south::create_points_batch))
        .route(
            "/points/{id}",
            get(south::get_point)
                .put(south::update_point)
                .delete(south::delete_point),
        )
        .route(
            "/points/{id}/value",
            get(south::point_value).post(south::write_point),
        )
        .route("/points/{id}/history", get(south::point_history))
        // 转发
        .route("/sink-kinds", get(north::sink_kinds))
        .route("/sinks", get(north::list_sinks).post(north::create_sink))
        .route("/sinks/test", post(north::test_sink))
        .route(
            "/sinks/{id}",
            get(north::get_sink)
                .put(north::update_sink)
                .delete(north::delete_sink),
        )
        .route(
            "/sinks/{id}/groups",
            get(north::sink_groups).put(north::set_sink_groups),
        )
        .route(
            "/plugins",
            get(north::list_plugins).post(north::create_plugin),
        )
        .route(
            "/plugins/{id}",
            get(north::get_plugin)
                .put(north::update_plugin)
                .delete(north::delete_plugin),
        )
        .route("/plugins/{id}/test", post(north::test_plugin))
        .route("/plugins/{name}/logs", get(north::plugin_logs).delete(north::clear_plugin_logs))
        .route("/plugins/upload", post(north::upload_plugin))
        .route("/plugin-center", get(north::list_center))
        .route("/plugin-center/install", post(north::install_from_center))
        // 告警
        .route(
            "/alarm-rules",
            get(alarm::list_rules).post(alarm::create_rule),
        )
        .route(
            "/alarm-rules/{id}",
            put(alarm::update_rule).delete(alarm::delete_rule),
        )
        .route("/alarms", get(alarm::list_alarms))
        .route("/alarms/{id}/ack", post(alarm::ack_alarm))
        // 系统
        .route(
            "/settings",
            get(system::get_settings).put(system::put_settings),
        )
        .route("/system/info", get(system::info))
        .route("/config/export", get(system::export))
        .route("/config/import", post(system::import))
        .route("/ws", get(ws::ws))
        .layer(from_extractor_with_state::<crate::auth::User, AppState>(
            state.clone(),
        ));

    let api = Router::new()
        .nest("/api", public.merge(protected))
        .with_state(state);
    api.merge(web::router())
}
