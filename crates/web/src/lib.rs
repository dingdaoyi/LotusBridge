//! LotusBridge web UI (Leptos CSR). One wasm binary, no Node.
pub mod api;
pub mod app;
pub mod model;
pub mod ui;
pub mod ws;

mod pages;

pub fn mount() {
    console_error_panic_hook::set_once();
    leptos::mount::mount_to_body(app::App)
}

pub use pages::*;
