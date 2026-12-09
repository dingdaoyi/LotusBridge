mod auth;
mod config;
mod error;
mod registry;
mod routes;
mod state;

use anyhow::Context;
use state::AppState;
use std::sync::Arc;

fn main() -> anyhow::Result<()> {
    let cfg = config::Config::load()?;
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new(&cfg.log_level));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .init();

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    rt.block_on(run(cfg))
}

async fn run(cfg: config::Config) -> anyhow::Result<()> {
    if let Some(dir) = std::path::Path::new(&cfg.db).parent() {
        if !dir.as_os_str().is_empty() {
            std::fs::create_dir_all(dir)
                .with_context(|| format!("创建目录 {} 失败", dir.display()))?;
        }
    }
    let opts = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(&cfg.db)
        .create_if_missing(true)
        .foreign_keys(true)
        .journal_mode(sqlx::sqlite::SqliteJournalMode::Wal);
    let db = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(5)
        .connect_with(opts)
        .await
        .context("打开数据库失败")?;
    sqlx::migrate!("./migrations")
        .run(&db)
        .await
        .context("执行数据库迁移失败")?;

    let secret = resolve_secret(&db, &cfg).await?;
    tracing::info!(db = %cfg.db, "database ready");

    let registry = registry::build_registry(&db).await?;
    tracing::info!(protocols = ?registry.metas().iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), "protocols registered");
    let engine = lotus_engine::Engine::new(db.clone(), registry);
    engine.spawn();
    tokio::spawn(routes::system::prune_alarms(db.clone()));

    let state = AppState {
        db,
        cfg: Arc::new(cfg),
        engine,
        secret: Arc::new(secret),
        started_at: chrono::Utc::now(),
    };
    let addr = format!("{}:{}", state.cfg.host, state.cfg.port);
    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .with_context(|| format!("监听 {addr} 失败"))?;
    tracing::info!(%addr, "LotusBridge v{} listening", env!("CARGO_PKG_VERSION"));

    let app = routes::router(state)
        .layer(tower_http::trace::TraceLayer::new_for_http())
        .layer(tower_http::cors::CorsLayer::permissive());
    axum::serve(listener, app).await.context("server error")?;
    Ok(())
}

/// config.auth.secret → setting._jwtSecret → freshly generated.
async fn resolve_secret(db: &sqlx::SqlitePool, cfg: &config::Config) -> anyhow::Result<String> {
    if let Some(s) = &cfg.auth.secret {
        return Ok(s.clone());
    }
    let stored: Option<String> =
        sqlx::query_scalar("SELECT value FROM setting WHERE key = '_jwtSecret'")
            .fetch_optional(db)
            .await?;
    if let Some(s) = stored {
        return Ok(s);
    }
    let s = uuid::Uuid::new_v4().to_string() + &uuid::Uuid::new_v4().to_string();
    sqlx::query("INSERT INTO setting (key, value) VALUES ('_jwtSecret', ?)")
        .bind(&s)
        .execute(db)
        .await?;
    Ok(s)
}
