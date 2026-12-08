use lotus_engine::Engine;
use std::sync::Arc;

#[derive(Clone)]
pub struct AppState {
    pub db: sqlx::SqlitePool,
    pub cfg: Arc<crate::config::Config>,
    pub engine: Arc<Engine>,
    pub secret: Arc<String>,
    pub started_at: chrono::DateTime<chrono::Utc>,
}
