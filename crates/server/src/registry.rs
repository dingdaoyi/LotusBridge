//! Protocol registry: builtins + one `ExecProtocol` per enabled `plugin` row of kind `protocol`.
use lotus_core::Result;
use lotus_drivers::{builtin_protocols, exec::ExecProtocol, Registry};
use sqlx::Row;
use std::sync::Arc;

pub async fn build_registry(db: &sqlx::SqlitePool) -> Result<Registry> {
    let mut ps = builtin_protocols();
    let rows = sqlx::query(
        "SELECT name, command FROM plugin WHERE enabled = 1 AND kind = 'protocol' ORDER BY id",
    )
    .fetch_all(db)
    .await
    .map_err(|e| lotus_core::Error::msg(e.to_string()))?;
    for r in &rows {
        let name: String = r
            .try_get("name")
            .map_err(|e| lotus_core::Error::msg(e.to_string()))?;
        let cmd: String = r
            .try_get("command")
            .map_err(|e| lotus_core::Error::msg(e.to_string()))?;
        match ExecProtocol::from_command(&name, &cmd).await {
            Ok(p) => ps.push(Arc::new(p)),
            Err(e) => tracing::error!(plugin = %name, "describe failed, skipping: {e}"),
        }
    }
    Ok(Registry::new(ps))
}

/// Rebuild the registry from the plugin table and make the engine reload its plan.
pub async fn rebuild(app: &crate::state::AppState) -> Result<()> {
    let r = build_registry(&app.db).await?;
    app.engine.replace_registry(r);
    app.engine.bump();
    Ok(())
}
