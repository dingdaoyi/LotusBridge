//! `GET /api/ws?token=` — live samples, alarms and device status.
//! ponytail: no per-client filtering or throttling yet; poller intervals bound the rate. Add a
//! `{"type":"subscribe","pointIds":[…]}` filter when a client needs a subset.
use crate::state::AppState;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::State;
use axum::response::Response;
use tokio::sync::broadcast;

pub async fn ws(
    State(app): State<AppState>,
    _user: crate::auth::User,
    ws: WebSocketUpgrade,
) -> Response {
    ws.on_upgrade(move |socket| handle(app, socket))
}

async fn handle(app: AppState, mut socket: WebSocket) {
    let mut rx = app.engine.bus.subscribe();
    let _ = socket.send(Message::Text(json_hello().into())).await;
    loop {
        tokio::select! {
            ev = rx.recv() => match ev {
                Ok(e) => {
                    let s = serde_json::to_string(&e).unwrap_or_default();
                    if socket.send(Message::Text(s.into())).await.is_err() {
                        break;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => break,
            },
            msg = socket.recv() => match msg {
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                Some(Ok(Message::Ping(p))) => { let _ = socket.send(Message::Pong(p)).await; }
                _ => {}
            },
        }
    }
}

fn json_hello() -> String {
    r#"{"type":"hello"}"#.to_string()
}
