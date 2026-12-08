//! Uniform JSON envelope and HTTP-aware errors. v1 returned 400 for everything and wrapped
//! only some handlers; here every handler returns `R<T>` and the status code is the truth.
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Serialize;

#[derive(Serialize)]
pub struct R<T> {
    pub code: i32,
    pub msg: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<T>,
}

impl<T> R<T> {
    pub fn ok(data: T) -> Json<R<T>> {
        Json(R {
            code: 200,
            msg: "ok".into(),
            data: Some(data),
        })
    }
}

pub fn ok() -> Json<R<serde_json::Value>> {
    R::ok(serde_json::Value::Null)
}

#[derive(Debug)]
pub struct AppError {
    pub status: StatusCode,
    pub msg: String,
}

impl AppError {
    pub fn new(status: StatusCode, msg: impl Into<String>) -> Self {
        Self {
            status,
            msg: msg.into(),
        }
    }
    pub fn bad_request(msg: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, msg)
    }
    pub fn not_found(what: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, format!("{}不存在", what.into()))
    }
    pub fn unauthorized() -> Self {
        Self::new(StatusCode::UNAUTHORIZED, "未登录或登录已过期")
    }
    pub fn internal(e: impl std::fmt::Display) -> Self {
        tracing::error!("{e}");
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, "服务器内部错误")
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let code = self.status.as_u16() as i32;
        (
            self.status,
            Json(R::<()> {
                code,
                msg: self.msg,
                data: None,
            }),
        )
            .into_response()
    }
}

impl From<lotus_core::Error> for AppError {
    fn from(e: lotus_core::Error) -> Self {
        match e {
            lotus_core::Error::Timeout(_) => Self::new(StatusCode::GATEWAY_TIMEOUT, e.to_string()),
            _ => Self::bad_request(e.to_string()),
        }
    }
}

impl From<sqlx::Error> for AppError {
    fn from(e: sqlx::Error) -> Self {
        if let sqlx::Error::Database(ref db) = e {
            if db.code().as_deref() == Some("2067") || db.code().as_deref() == Some("1555") {
                return Self::bad_request("名称或地址已存在");
            }
        }
        Self::internal(e)
    }
}

pub type ApiResult<T> = std::result::Result<Json<R<T>>, AppError>;

pub fn now() -> String {
    chrono::Utc::now().to_rfc3339()
}
