//! Small UI primitives. Nothing here that plain CSS classes can't express — only repeated structure.
use crate::model::{fmt_json, Doc};
use leptos::prelude::*;
use serde_json::{json, Value as Json};
use wasm_bindgen::JsCast;
use std::sync::OnceLock;

// ─────────── toast ───────────

type Toast = (u32, &'static str, String);
static TOASTS: OnceLock<RwSignal<Vec<Toast>>> = OnceLock::new();
static SEQ: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);

pub fn toast(level: &'static str, msg: &str) {
    let id = SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let s = toasts();
    s.update(|v| v.push((id, level, msg.to_string())));
    wasm_bindgen_futures::spawn_local(async move {
        gloo_timers::future::TimeoutFuture::new(if level == "crit" { 8000 } else { 3500 }).await;
        s.update(|v| v.retain(|t| t.0 != id));
    });
}

/// `For` key for list rows: `id` plus the row's content, so a refetched/edited row is rebuilt
/// instead of keeping its stale `RwSignal::new(item)` copy.
pub fn row_key<T: serde::Serialize>(id: i64, item: &T) -> String {
    format!("{id}:{}", serde_json::to_string(item).unwrap_or_default())
}

/// Reactive globals must be owned by a long-lived Owner, not by whichever component touches
/// them first: component-owned signals are disposed when that component unmounts.
pub fn global<T: 'static>(make: impl FnOnce() -> T) -> T {
    static ROOT: OnceLock<Owner> = OnceLock::new();
    ROOT.get_or_init(Owner::new).with(make)
}

fn toasts() -> RwSignal<Vec<Toast>> {
    *TOASTS.get_or_init(|| global(|| RwSignal::new(Vec::new())))
}

#[component]
pub fn Toasts() -> impl IntoView {
    let list = toasts();
    view! {
        <div class="toasts">
            <For each=move || list.get() key=|t| t.0 let:t>
                <div class=format!("toast {}", t.1)>{t.2.clone()}</div>
            </For>
        </div>
    }
}

// ─────────── dialog ───────────

#[component]
pub fn Dialog(open: RwSignal<bool>, #[prop(into)] title: Signal<String>, #[prop(optional)] size: &'static str, #[prop(optional)] footer: Option<ChildrenFn>, children: ChildrenFn) -> impl IntoView {
    let cls: &'static str = match size { "sm" => "dialog sm", "lg" => "dialog lg", _ => "dialog" };
    let has_footer = footer.is_some();
    let footer = StoredValue::new(footer);
    let children = StoredValue::new(children);
    view! {
        <Show when=move || open.get()>
            <div class="mask" on:click=move |_| open.set(false)>
                <div class=cls on:click=|e: leptos::ev::MouseEvent| e.stop_propagation()>
                    <div class="hd">
                        <h3>{move || title.get()}</h3>
                            <button class="x" on:click=move |_| open.set(false)>"×"</button>
                        </div>
                    <div class="bd">{children.with_value(|c| c())}</div>
                    <Show when=move || has_footer>
                        <div class="ft">{footer.with_value(|f| f.as_ref().map(|f| f()))}</div>
                    </Show>
                </div>
            </div>
        </Show>
    }
}

/// Native `confirm()`; swap for a custom dialog only if styling ever matters.
pub fn confirm(msg: &str) -> bool {
    window().confirm_with_message(msg).unwrap_or(false)
}

/// `confirm("<prefix>「<name>」<suffix>")` — exists so view! handlers never contain `format!`
/// braces (the view! macro mis-tokenises `{}` inside inline handler strings).
/// Read a `File` as text on the browser thread (web-sys `read_as_text` is callback-based here).
pub fn read_file_text(f: web_sys::File, cb: impl FnOnce(String) + 'static) {
    let fr = web_sys::FileReader::new().unwrap();
    let fr2 = fr.clone();
    let c = wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::Event)>::once_into_js(move |_| {
        cb(fr2.result().ok().and_then(|v| v.as_string()).unwrap_or_default());
    });
    fr.set_onloadend(Some(c.unchecked_ref()));
    let _ = fr.read_as_text(&f);
}

pub fn confirm_msg(prefix: &str, name: &str, suffix: &str) -> bool {
    confirm(&format!("{prefix}「{name}」{suffix}"))
}

/// Inline SVG device illustration (fallback where no artwork is available).
#[component]
pub fn DeviceArt(#[prop(into)] online: Signal<bool>, #[prop(into)] danger: Signal<bool>) -> impl IntoView {
    let stroke = move || if danger.get() { "#e13344" } else if online.get() { "#22bec2" } else { "#58898a" };
    let glow = move || if online.get() && !danger.get() { "#22bec2" } else { "transparent" };
    view! {
        <svg viewBox="0 0 120 96" xmlns="http://www.w3.org/2000/svg">
            <g fill="none" stroke=stroke stroke-width="1.5" filter=move || format!("drop-shadow(0 0 6px {})", glow())>
                <path d="M60 14 L96 32 L60 50 L24 32 Z" fill="#142e41"/>
                <path d="M24 32 L60 50 L60 82 L24 64 Z" fill="#10171f"/>
                <path d="M96 32 L60 50 L60 82 L96 64 Z" fill="#0c131a"/>
                <circle cx="60" cy="32" r="4" fill=stroke />
                <path d="M36 44 L48 50 M72 56 L84 50" stroke-dasharray="2 2"/>
            </g>
        </svg>
    }
}

// ─────────── tag / status ───────────

#[component]
pub fn Tag(#[prop(into)] text: Signal<String>, #[prop(optional)] level: &'static str) -> impl IntoView {
    view! { <span class=format!("tag {level}")>{move || text.get()}</span> }
}

/// Device status → (label, tag class).
pub fn status_tag(state: &str) -> (&'static str, &'static str, &'static str) {
    match state {
        "online" => ("正常", "ok", "on"),
        "connecting" => ("链接中", "info", "on"),
        "disabled" => ("已断开", "off", "off"),
        "offline" => ("已断开", "off", "off"),
        "error" => ("协议错误", "err", "off"),
        "removed" => ("已删除", "off", "off"),
        // enabled but no poll result yet
        _ => ("链接中", "warn", "on"),
    }
}

// ─────────── form field ───────────

#[component]
pub fn Field(#[prop(into)] label: String, #[prop(optional)] required: bool, #[prop(optional, into)] help: Option<String>, #[prop(optional, into)] class: Option<String>, children: ChildrenFn) -> impl IntoView {
    view! {
        <div class=move || class.as_deref().filter(|c| !c.is_empty()).map(|c| format!("field {c}")).unwrap_or_else(|| "field".into())>
            <label>{label}{move || required.then(|| view! { <span class="req">"*"</span> })}</label>
            {children()}
            {move || help.as_ref().filter(|h| !h.is_empty()).map(|h| view! { <span class="help">{h.clone()}</span> })}
        </div>
    }
}

/// `<input>` bound to a string signal.
#[component]
pub fn TextInput(#[prop(into)] value: RwSignal<String>, #[prop(optional, into)] placeholder: String, #[prop(optional)] sm: bool, #[prop(optional)] r#type: &'static str) -> impl IntoView {
    let class = if sm { "input sm" } else { "input" };
    view! {
        <input class=class type=r#type placeholder=placeholder prop:value=move || value.get()
            on:input=move |e| value.set(event_target_value(&e)) />
    }
}

/// `<input>` bound to a string signal that holds a number.
#[component]
pub fn NumInput(#[prop(into)] value: RwSignal<String>, #[prop(optional)] placeholder: &'static str, #[prop(optional)] sm: bool) -> impl IntoView {
    let class = if sm { "input sm" } else { "input" };
    view! {
        <input class=class type="number" step="any" placeholder=placeholder prop:value=move || value.get()
            on:input=move |e| value.set(event_target_value(&e)) />
    }
}

// ─────────── pagination ───────────

#[component]
pub fn Pagination(#[prop(into)] total: Signal<i64>, page: RwSignal<i64>, #[prop(default = 20)] size: i64) -> impl IntoView {
    let pages = Memo::new(move |_| ((total.get() + size - 1) / size).max(1));
    // page out of range after a delete → clamp
    Effect::new(move |_| {
        if page.get() > pages.get() {
            page.set(pages.get());
        }
    });
    let window = Memo::new(move |_| {
        let (p, n) = (page.get(), pages.get());
        let start = (p - 2).max(1);
        let end = (start + 4).min(n);
        (start.max(end - 4), end)
    });
    view! {
        <div class="pager">
            <span>"共 " {move || total.get()} " 条"</span>
            <button on:click=move |_| page.update(|p| *p = (*p - 1).max(1))>"‹"</button>
            <For each=move || { let (a, b) = window.get(); (a..=b).collect::<Vec<_>>() } key=|p| *p let:p>
                <button class=move || (p == page.get()).then_some("cur").unwrap_or("") on:click=move |_| page.set(p)>{p}</button>
            </For>
            <button on:click=move |_| page.update(|p| *p = (*p + 1).min(pages.get()))>"›"</button>
        </div>
    }
}

// ─────────── schema-driven form ───────────

/// Dotted set: `value[key] = v`.
fn set_path(value: &RwSignal<Json>, key: &str, v: Json) {
    let key = key.to_string();
    value.update(|root| {
        if let Some(obj) = root.as_object_mut() {
            obj.insert(key, v);
        }
    });
}

/// Render a JSON Schema `object` as a form bound to `value`. Handles string / number / integer /
/// boolean / enum / `ui:widget: password`; `default`s are applied once on mount for missing keys.
#[component]
pub fn SchemaForm(#[prop(into)] schema: Signal<Json>, value: RwSignal<Json>) -> impl IntoView {
    // apply defaults once
    Effect::new(move |_| {
        let schema = schema.get();
        value.update(|v| apply_defaults(v, &schema));
    });
    let props = Memo::new(move |_| {
        let schema = schema.get();
        let mut v: Vec<(String, Json)> = schema
            .get("properties")
            .and_then(Json::as_object)
            .map(|m| m.iter().map(|(k, p)| (k.clone(), p.clone())).collect())
            .unwrap_or_default();
        // required fields first
        let req: Vec<String> = schema.get("required").and_then(Json::as_array).map(|a| a.iter().filter_map(Json::as_str).map(String::from).collect()).unwrap_or_default();
        v.sort_by_key(|(k, _)| !req.contains(k));
        v
    });
    view! {
        <div class="form-grid">
            <For each=move || props.get() key=|kv| kv.0.clone() let:kv>
                <SchemaField key=kv.0.clone() prop=kv.1.clone() value required=req_contains(&schema.get(), &kv.0) />
            </For>
        </div>
    }
}

fn req_contains(schema: &Json, k: &str) -> bool {
    schema.get("required").and_then(Json::as_array).map_or(false, |a| a.iter().any(|x| x.as_str() == Some(k)))
}

fn apply_defaults(v: &mut Json, schema: &Json) {
    let Some(props) = schema.get("properties").and_then(Json::as_object) else { return };
    if !v.is_object() {
        *v = json!({});
    }
    for (k, p) in props {
        let obj = v.as_object_mut().unwrap();
        let missing = obj.get(k).map_or(true, |x| x.is_null());
        if missing {
            if let Some(d) = p.get("default") {
                obj.insert(k.clone(), d.clone());
            } else if p.get("type").and_then(Json::as_str) == Some("object") {
                obj.insert(k.clone(), json!({}));
            }
        }
        if let Some(nested) = p.get("properties") {
            if let Some(child) = obj.get_mut(k) {
                apply_defaults(child, p);
                let _ = nested;
            }
        }
    }
}

/// One field of a schema form. Keys that point at nested objects recurse.
#[component]
fn SchemaField(key: String, prop: Json, value: RwSignal<Json>, #[prop(into)] required: bool) -> impl IntoView {
    let label = prop.get("title").and_then(Json::as_str).unwrap_or(&key).to_string();
    let ty = prop.get("type").and_then(Json::as_str).unwrap_or("string").to_string();
    let help = prop.get("description").and_then(Json::as_str).map(String::from);

    if ty == "object" {
        let nested = RwSignal::new(value.with(|v| v.get(&key).cloned()).unwrap_or(json!({})));
        let key = key.clone();
        Effect::new(move |_| set_path(&value, &key, nested.get()));
        return view! { <div class="span2"><div class="sec-title">{label.clone()}</div><SchemaForm schema=move || prop.clone() value=nested /></div> }.into_any();
    }
    // mirrored string signal so typing "1." doesn't get clobbered by the number round-trip
    let text = RwSignal::new(value.with(|v| v.get(&key).map(fmt_json).filter(|s| s != "—").unwrap_or_default()));
    let commit = {
        let key = key.clone();
        let ty = ty.clone();
        move |s: String| {
            text.set(s.clone());
            let j = match ty.as_str() {
                "integer" => s.trim().parse::<f64>().map(|f| json!(f as i64)).unwrap_or(Json::Null),
                "number" => s.trim().parse::<f64>().map(|f| json!(f)).unwrap_or(Json::Null),
                _ => json!(s),
            };
            set_path(&value, &key, j);
        }
    };
    // Copy, so the `Fn` children closures below can capture it
    let commit = StoredValue::new(commit);
    if let Some(opts) = prop.get("enum").and_then(Json::as_array) {
        let options: Vec<String> = opts.iter().map(fmt_json).collect();
        let options = StoredValue::new(options);
        return view! {
            <Field label=label.clone() required=required help=help.clone().unwrap_or_default()>
                <select class="select" prop:value=move || text.get()
                    on:change=move |e| commit.with_value(|c| c(event_target_value(&e)))>
                    <option value="">"请选择"</option>
                    <For each=move || options.with_value(|o| o.clone()) key=|o| o.clone() let:o>
                        <option value=o.clone()>{o.clone()}</option>
                    </For>
                </select>
            </Field>
        }
        .into_any();
    }
    if ty == "boolean" {
        let key2 = StoredValue::new(key.clone());
        let checked = Memo::new(move |_| value.with(|v| v.get(&key).and_then(Json::as_bool).unwrap_or(false)));
        return view! {
            <Field label=label.clone() required=required help=help.clone().unwrap_or_default()>
                <label class="radio-row"><input type="checkbox" prop:checked=checked
                    on:change=move |e| key2.with_value(|k| set_path(&value, k, json!(event_target_checked(&e)))) />{label.clone()}</label>
            </Field>
        }
        .into_any();
    }
    let input_type = if prop.get("ui:widget").and_then(Json::as_str) == Some("password") { "password" } else { "text" };
    let is_num = ty == "number" || ty == "integer";
    view! {
        <Field label=label.clone() required=required help=help.unwrap_or_default()>
            <input class="input" type=if is_num { "number" } else { input_type } placeholder="请输入"
                prop:value=move || text.get() on:input=move |e| commit.with_value(|c| c(event_target_value(&e))) />
        </Field>
    }
    .into_any()
}

// ─────────── protocol doc panel ───────────

#[component]
pub fn DocPanel(#[prop(into)] doc: Signal<Doc>) -> impl IntoView {
    move || {
        let doc = doc.get();
        (doc.title.is_some() || doc.body_md.is_some() || doc.url.is_some()).then(|| {
            view! {
                <div class="doc">
                    <h4>{doc.title.clone().unwrap_or_else(|| "说明".into())}</h4>
                    {doc.url.as_ref().map(|u| view! { <p><a href=u.clone() target="_blank">{u.clone()}</a></p> })}
                    <pre>{doc.body_md.clone().unwrap_or_default()}</pre>
                    {doc.image.clone().map(|i| view! { <img src=i alt="" /> })}
                </div>
            }
        })
    }
}
