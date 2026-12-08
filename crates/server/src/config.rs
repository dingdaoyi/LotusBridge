//! `lotus.toml` + `LOTUS_*` env overrides.
//!
//! ```toml
//! db = "./data/lotus.db"
//! port = 8000
//! log_level = "info"
//! [auth]
//! username = "admin"
//! password = "admin"
//! expire_minutes = 1440
//! plugin_center_url = "https://raw.githubusercontent.com/dingdaoyi/lotus-plugins/main/index.json"
//! ```
use anyhow::{Context, Result};
use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Config {
    pub db: String,
    pub host: String,
    pub port: u16,
    pub log_level: String,
    pub auth: AuthCfg,
    /// 「插件中心」索引地址；留空则不显示插件中心。
    pub plugin_center_url: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct AuthCfg {
    pub username: String,
    pub password: String,
    /// JWT secret; when absent it is loaded from (or generated into) the `setting` table.
    pub secret: Option<String>,
    pub expire_minutes: i64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            db: "./data/lotus.db".into(),
            host: "0.0.0.0".into(),
            port: 8000,
            log_level: "info".into(),
            auth: AuthCfg::default(),
            plugin_center_url: "https://raw.githubusercontent.com/dingdaoyi/lotus-plugins/main/index.json".into(),
        }
    }
}

impl Default for AuthCfg {
    fn default() -> Self {
        Self {
            username: "admin".into(),
            password: "admin".into(),
            secret: None,
            expire_minutes: 1440,
        }
    }
}

impl Config {
    pub fn load() -> Result<Config> {
        let path = std::env::var("LOTUS_CONFIG").unwrap_or_else(|_| "lotus.toml".into());
        let c = config::Config::builder()
            .add_source(config::File::with_name(&path).required(false))
            .add_source(
                config::Environment::with_prefix("LOTUS")
                    .prefix_separator("_")
                    .separator("__"),
            )
            .build()
            .with_context(|| format!("读取配置 {path} 失败"))?;
        Ok(c.try_deserialize().unwrap_or_default())
    }
}
