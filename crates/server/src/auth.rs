//! JWT auth against the single admin account in the config. `User` is an extractor.
use crate::error::{ApiResult, AppError, R};
use crate::state::AppState;
use axum::extract::{FromRequestParts, State};
use axum::http::request::Parts;
use axum::Json;
use jsonwebtoken::{decode, encode, DecodingKey, EncodingKey, Header, Validation};
use serde::{Deserialize, Serialize};
use std::future::Future;

#[derive(Debug, Serialize, Deserialize)]
pub struct Claims {
    pub sub: String,
    pub iat: i64,
    pub exp: i64,
}

#[derive(Deserialize)]
pub struct LoginReq {
    pub username: String,
    pub password: String,
}

pub async fn login(
    State(app): State<AppState>,
    Json(req): Json<LoginReq>,
) -> ApiResult<serde_json::Value> {
    if req.username != app.cfg.auth.username || !verify_password(&app, &req.password).await {
        return Err(AppError::new(
            axum::http::StatusCode::UNAUTHORIZED,
            "用户名或密码错误",
        ));
    }
    let now = chrono::Utc::now().timestamp();
    let claims = Claims {
        sub: req.username,
        iat: now,
        exp: now + app.cfg.auth.expire_minutes * 60,
    };
    let key = EncodingKey::from_secret(app.secret.as_bytes()).map_err(AppError::internal)?;
    let token = encode(&Header::default(), &claims, &key).map_err(AppError::internal)?;
    Ok(R::ok(
        serde_json::json!({ "token": token, "expiresIn": app.cfg.auth.expire_minutes * 60 }),
    ))
}

/// Password stored as `<salt>$<sha256(salt + password)>` in `setting._passwordHash`; until the
/// operator changes it, the password from the config file applies (which may be the default).
async fn stored_hash(app: &AppState) -> Option<String> {
    sqlx::query_scalar("SELECT value FROM setting WHERE key = '_passwordHash'")
        .fetch_optional(&app.db)
        .await
        .ok()
        .flatten()
}

fn hash(salt: &str, password: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(salt.as_bytes());
    h.update(password.as_bytes());
    format!("{:x}", h.finalize())
}

pub async fn verify_password(app: &AppState, password: &str) -> bool {
    match stored_hash(app).await {
        Some(stored) => stored
            .split_once('$')
            .is_some_and(|(salt, digest)| constant_time_eq(&hash(salt, password), digest)),
        None => app.cfg.auth.password == password,
    }
}

/// Fixed-time comparison so a wrong guess does not leak how much of it was right.
fn constant_time_eq(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

#[derive(serde::Deserialize)]
pub struct ChangePassword {
    #[serde(rename = "oldPassword")]
    pub old_password: String,
    #[serde(rename = "newPassword")]
    pub new_password: String,
}

pub async fn change_password(
    State(app): State<AppState>,
    _user: User,
    Json(req): Json<ChangePassword>,
) -> ApiResult<serde_json::Value> {
    if !verify_password(&app, &req.old_password).await {
        return Err(AppError::new(axum::http::StatusCode::UNAUTHORIZED, "旧密码不正确"));
    }
    if req.new_password.chars().count() < 6 {
        return Err(AppError::bad_request("新密码至少 6 位"));
    }
    let salt = uuid::Uuid::new_v4().simple().to_string();
    let value = format!("{salt}${}", hash(&salt, &req.new_password));
    sqlx::query("INSERT INTO setting (key, value) VALUES ('_passwordHash', ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value")
        .bind(value)
        .execute(&app.db)
        .await?;
    Ok(R::ok(serde_json::json!({})))
}

/// Authenticated user. Accepts `Authorization: Bearer <jwt>` or `?token=` (for WebSocket).
#[derive(Clone, Debug)]
pub struct User {
    pub name: String,
}

impl FromRequestParts<AppState> for User {
    type Rejection = AppError;

    fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> impl Future<Output = Result<Self, Self::Rejection>> + Send {
        let token = parts
            .headers
            .get(axum::http::header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .map(String::from)
            .or_else(|| {
                parts
                    .uri
                    .query()
                    .and_then(|q| urlform(q).get("token").cloned())
            });
        let secret = state.secret.clone();
        async move {
            let token = token.ok_or_else(AppError::unauthorized)?;
            let key = DecodingKey::from_secret(secret.as_bytes())
                .map_err(|_| AppError::unauthorized())?;
            let data = decode::<Claims>(&token, &key, &Validation::default())
                .map_err(|_| AppError::unauthorized())?;
            Ok(User {
                name: data.claims.sub,
            })
        }
    }
}

fn urlform(q: &str) -> std::collections::HashMap<String, String> {
    q.split('&')
        .filter_map(|kv| kv.split_once('='))
        .map(|(k, v)| (k.to_string(), percent_decode(v)))
        .collect()
}

/// Minimal percent-decoding (no dependency for one query param).
fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() + 0 && i + 2 <= b.len() - 1 {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).replace('+', " ")
}

/// `GET /me` — lets the frontend validate a stored token.
pub async fn me(user: User) -> ApiResult<serde_json::Value> {
    Ok(R::ok(serde_json::json!({ "username": user.name })))
}
