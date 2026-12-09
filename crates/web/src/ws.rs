//! Live events over `/api/ws`. A single global signal holds the latest event; pages react with `Effect`.
//! Auto-reconnects with a 2 s pause. One signal holds the latest event; add per-topic
//! signals if a page ever needs to filter high-rate batches.
use crate::model::{AlarmEvent, Batch};
use leptos::prelude::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::JsCast;
use web_sys::WebSocket;

#[derive(Debug, Clone)]
pub enum Live {
    Connected,
    Batch(Batch),
    Alarm(AlarmEvent),
    Status { device_id: i64, state: String, reason: Option<String> },
}

static LAST: OnceLock<RwSignal<Option<Live>>> = OnceLock::new();
static LIVE: OnceLock<RwSignal<bool>> = OnceLock::new();
static ALARMS: OnceLock<RwSignal<Vec<AlarmEvent>>> = OnceLock::new();
static STARTED: AtomicBool = AtomicBool::new(false);

pub fn last() -> RwSignal<Option<Live>> {
    *LAST.get_or_init(|| crate::ui::global(|| RwSignal::new(None)))
}

pub fn live() -> RwSignal<bool> {
    *LIVE.get_or_init(|| crate::ui::global(|| RwSignal::new(false)))
}

/// Alarms that arrived over WS since the page loaded (badge + toasts).
pub fn alarms() -> RwSignal<Vec<AlarmEvent>> {
    *ALARMS.get_or_init(|| crate::ui::global(|| RwSignal::new(Vec::new())))
}

/// Idempotent; the layout calls it once it has a token.
pub fn connect() {
    if STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    wasm_bindgen_futures::spawn_local(async move {
        loop {
            let Some(tok) = crate::api::token().get() else {
                gloo_timers::future::TimeoutFuture::new(2000).await;
                continue;
            };
            let host = window().location().host().unwrap_or_default();
            let scheme = if window().location().protocol().unwrap_or_default() == "https:" { "wss:" } else { "ws:" };
            let url = format!("{scheme}//{host}/api/ws?token={tok}");
            match WebSocket::new(&url) {
                Ok(ws) => {
                    wire(&ws);
                    live().set(true);
                    last().set(Some(Live::Connected));
                    wait_closed(&ws).await;
                }
                Err(e) => leptos::logging::warn!("ws connect failed: {e:?}"),
            }
            live().set(false);
            gloo_timers::future::TimeoutFuture::new(2000).await;
            if crate::api::token().get().is_none() {
                last().set(None);
                STARTED.store(false, Ordering::SeqCst);
                return;
            }
        }
    });
}

fn wire(ws: &WebSocket) {
    let onmsg = Closure::<dyn FnMut(web_sys::MessageEvent)>::new(move |e: web_sys::MessageEvent| {
        let Some(txt) = e.data().as_string() else { return };
        match serde_json::from_str::<Live>(&txt) {
            Ok(Live::Connected) => {}
            Ok(Live::Alarm(a)) => {
                if !a.cleared {
                    alarms().update(|v| {
                        if v.len() > 200 {
                            v.pop();
                        }
                        v.insert(0, a.clone())
                    });
                    crate::ui::toast(if a.level == "info" { "info" } else { "err" }, &a.message);
                }
                last().set(Some(Live::Alarm(a)));
            }
            Ok(ev) => last().set(Some(ev)),
            Err(e) => leptos::logging::warn!("ws parse: {e}"),
        }
    });
    ws.set_onmessage(Some(onmsg.as_ref().unchecked_ref()));
    onmsg.forget();
}

/// Resolves when the socket closes (poll a flag the onclose handler sets).
async fn wait_closed(ws: &WebSocket) {
    let closed = std::rc::Rc::new(std::cell::Cell::new(false));
    let c = {
        let closed = closed.clone();
        Closure::<dyn FnMut(web_sys::CloseEvent)>::new(move |_| closed.set(true))
    };
    ws.set_onclose(Some(c.as_ref().unchecked_ref()));
    c.forget();
    while !closed.get() {
        gloo_timers::future::TimeoutFuture::new(200).await;
    }
}

impl<'de> serde::Deserialize<'de> for Live {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(serde::Deserialize)]
        #[serde(tag = "type", rename_all = "camelCase")]
        enum Raw {
            Hello,
            Batch(Batch),
            Alarm(AlarmEvent),
            Status { device_id: i64, state: String, #[serde(default)] reason: Option<String> },
        }
        Ok(match Raw::deserialize(d)? {
            Raw::Hello => Live::Connected,
            Raw::Batch(b) => Live::Batch(b),
            Raw::Alarm(a) => Live::Alarm(a),
            Raw::Status { device_id, state, reason } => Live::Status { device_id, state, reason },
        })
    }
}
