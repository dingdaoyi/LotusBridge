//! Typed REST client. Every call unwraps the server's `{code,msg,data}` envelope; 401 clears the token.
use gloo_net::http::Request;
use leptos::prelude::*;
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::Value as Json;
use std::sync::OnceLock;

#[derive(Debug, Clone, PartialEq)]
pub struct ApiErr {
    pub status: u16,
    pub msg: String,
}

impl std::fmt::Display for ApiErr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.msg)
    }
}

static TOKEN: OnceLock<RwSignal<Option<String>>> = OnceLock::new();

/// JWT persisted in localStorage("lotus_token").
pub fn token() -> RwSignal<Option<String>> {
    *TOKEN.get_or_init(|| {
        let t = window().local_storage().ok().flatten().and_then(|s| s.get("lotus_token").ok().flatten()).filter(|s| !s.is_empty());
        RwSignal::new(t)
    })
}

pub fn set_token(t: Option<String>) {
    token().set(t.clone());
    if let Some(ls) = window().local_storage().ok().flatten() {
        match &t {
            Some(v) => {
                let _ = ls.set("lotus_token", v);
            }
            None => {
                let _ = ls.remove_item("lotus_token");
            }
        }
    }
}

async fn call<T: DeserializeOwned>(method: &str, path: &str, body: Option<Json>) -> Result<T, ApiErr> {
    let url = format!("/api{path}");
    let mut req = match method {
        "POST" => Request::post(&url),
        "PUT" => Request::put(&url),
        "DELETE" => Request::delete(&url),
        _ => Request::get(&url),
    };
    if let Some(t) = token().get() {
        req = req.header("authorization", &format!("Bearer {t}"));
    }
    if body.is_some() {
        req = req.header("content-type", "application/json");
    }
    let req = req.body(body.map(|b| b.to_string())).map_err(|e| ApiErr { status: 0, msg: e.to_string() })?;
    let resp = req.send().await.map_err(|e| ApiErr { status: 0, msg: format!("网络错误: {}", e) })?;
    let status = resp.status();
    let text = resp.text().await.map_err(|e| ApiErr { status, msg: e.to_string() })?;
    if status == 401 {
        set_token(None);
        let _ = window().location().set_href("/login");
        return Err(ApiErr { status, msg: "未登录或登录已过期".into() });
    }
    let v: Json = serde_json::from_str(&text).map_err(|_| ApiErr { status, msg: text.chars().take(200).collect() })?;
    let code = v["code"].as_i64().unwrap_or(status as i64);
    if code != 200 {
        return Err(ApiErr { status: if code == 0 { status } else { code as u16 }, msg: v["msg"].as_str().unwrap_or_default().to_string() });
    }
    // `data: null` is a valid success (e.g. DELETE): for `T = Json` it deserializes to `Json::Null`
    serde_json::from_value(v["data"].clone()).map_err(|e| ApiErr { status, msg: format!("响应解析失败: {e}") })
}

fn js_err(e: &wasm_bindgen::JsValue) -> String {
    e.as_string().unwrap_or_else(|| format!("{e:?}"))
}

#[derive(Clone, Copy, Default)]
pub struct Api;

impl Api {
    pub async fn get<T: DeserializeOwned>(path: &str) -> Result<T, ApiErr> {
        call("GET", path, None).await
    }
    pub async fn post<T: DeserializeOwned, B: Serialize + ?Sized>(path: &str, body: &B) -> Result<T, ApiErr> {
        call("POST", path, serde_json::to_value(body).ok()).await
    }
    pub async fn put<T: DeserializeOwned, B: Serialize + ?Sized>(path: &str, body: &B) -> Result<T, ApiErr> {
        call("PUT", path, serde_json::to_value(body).ok()).await
    }
    pub async fn delete<T: DeserializeOwned>(path: &str) -> Result<T, ApiErr> {
        call("DELETE", path, None).await
    }
    /// Send a raw JSON body (schema-driven forms).
    pub async fn post_json<T: DeserializeOwned>(path: &str, body: Json) -> Result<T, ApiErr> {
        call("POST", path, Some(body)).await
    }
    pub async fn put_json<T: DeserializeOwned>(path: &str, body: Json) -> Result<T, ApiErr> {
        call("PUT", path, Some(body)).await
    }
}

/// Turn an `ApiErr` into a toast (for action buttons).
pub fn report(r: Result<(), ApiErr>) -> bool {
    match r {
        Ok(()) => true,
        Err(e) => {
            crate::ui::toast("err", &e.msg);
            false
        }
    }
}
