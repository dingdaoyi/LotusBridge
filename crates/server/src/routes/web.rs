//! Embedded SPA. Files come from `web/dist` (built by `make web`); unknown paths fall back to
//! `index.html` so the Vue router owns client-side routes.
use axum::http::{header, Uri};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use axum::Router;

#[cfg(feature = "embed-web")]
#[derive(rust_embed::Embed)]
#[folder = "../../web/dist/"]
struct Web;

pub fn router() -> Router {
    #[cfg(feature = "embed-web")]
    {
        Router::new().fallback(get(index))
    }
    #[cfg(not(feature = "embed-web"))]
    {
        Router::new()
    }
}

#[cfg(feature = "embed-web")]
async fn index(uri: Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    let path = if path.is_empty() { "index.html" } else { path };
    if let Some(f) = Web::get(path) {
        let mime = mime_guess::from_path(path).first_or_octet_stream();
        return ([(header::CONTENT_TYPE, mime.as_ref())], f.data.into_owned()).into_response();
    }
    match Web::get("index.html") {
        Some(f) => Html(f.data.into_owned()).into_response(),
        None => (
            axum::http::StatusCode::NOT_FOUND,
            "web/dist 未构建：先运行 make web",
        )
            .into_response(),
    }
}
