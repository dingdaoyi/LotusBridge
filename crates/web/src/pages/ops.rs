//! 登录、消息提醒、系统管理。
use crate::model::*;
use crate::ui::*;
use crate::{api, api::Api, ws};
use leptos::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::spawn_local;
use leptos_router::{components::*, hooks::*, path, NavigateOptions};
use serde_json::{json, Value as Json};
use std::collections::BTreeMap;
use std::sync::Arc;

// ═══════════ 登录 ═══════════

#[component]
pub fn Login() -> impl IntoView {
    let u = RwSignal::new("admin".to_string());
    let p = RwSignal::new(String::new());
    let err = RwSignal::new(None::<String>);
    let busy = RwSignal::new(false);
    let submit = move |e: leptos::ev::SubmitEvent| {
        e.prevent_default();
        busy.set(true);
        let (u, p) = (u.get(), p.get());
        spawn_local(async move {
            match Api::post::<Json, _>("/auth/login", &json!({"username": u, "password": p})).await {
                Ok(v) => {
                    api::set_token(v["token"].as_str().map(String::from));
                    let _ = window().location().set_href("/");
                }
                Err(e) => {
                    err.set(Some(e.msg));
                    busy.set(false);
                }
            }
        });
    };
    view! {
        <div class="login-wrap">
            <form class="login" on:submit=submit>
                <img class="lotus" src="/art/logo.png" alt="" />
                <h2>"LotusBridge 边缘计算器"</h2>
                <Field label="用户名"><TextInput value=u placeholder="admin" /></Field>
                <div class="mt8" />
                <Field label="密码"><TextInput value=p r#type="password" placeholder="••••••" /></Field>
                {move || err.get().map(|e| view! { <div class="err mt8">{e}</div> })}
                <button class="btn primary" type="submit" disabled=move || busy.get()>{move || if busy.get() { "登录中…" } else { "登录" }}</button>
            </form>
        </div>
    }
}

// ═══════════ 消息提醒 ═══════════

#[component]
pub fn Alarms() -> impl IntoView {
    let tab = RwSignal::new("active".to_string());
    let page = RwSignal::new(1i64);
    let list = LocalResource::new(move || { let (t, p) = (tab.get(), page.get()); async move {
        let path = if t == "rules" { String::from("/alarm-rules") } else {
            format!("/alarms?page={p}&size=50{}", if t == "active" { "&active=1" } else { "" })
        };
        Api::get::<Json>(&path).await
    } });
    Effect::new(move |_| {
        if matches!(ws::last().try_get(), Some(Some(ws::Live::Alarm(_)))) {
            list.refetch();
        }
    });
    let devices = LocalResource::new(|| Api::get::<Vec<Device>>("/devices"));
    let groups = LocalResource::new(|| Api::get::<Vec<Group>>("/groups"));
    let points = LocalResource::new(|| Api::get::<Page<Point>>("/points?size=500"));
    let show_rule = RwSignal::new(false);
    view! {
        <div class="page">
            <div class="tabs">
                <button class=move || (tab.get() == "active").then_some("active").unwrap_or("") on:click=move |_| { tab.set("active".into()); page.set(1); }>"未恢复"</button>
                <button class=move || (tab.get() == "all").then_some("active").unwrap_or("") on:click=move |_| { tab.set("all".into()); page.set(1); }>"全部"</button>
                <button class=move || (tab.get() == "rules").then_some("active").unwrap_or("") on:click=move |_| { tab.set("rules".into()); }>"规则"</button>
            </div>
            <div class="toolbar">
                <span class="muted">{move || format!("实时告警 {}", ws::alarms().with(|v| v.len()))}</span>
                <div class="spacer" />
                <Show when=move || tab.get() == "rules"><button class="btn primary" on:click=move |_| show_rule.set(true)>"＋ 新增规则"</button></Show>
            </div>
            {move || match tab.get().as_str() {
                "rules" => view! { <RulesList points devices groups /> }.into_any(),
                _ => view! { <AlarmList list page /> }.into_any(),
            }}
            <RuleForm open=show_rule points groups devices list />
        </div>
    }
}

#[component]
fn AlarmList(list: LocalResource<Result<Json, crate::api::ApiErr>>, page: RwSignal<i64>) -> impl IntoView {
    move || match list.get() {
        Some(Ok(v)) => {
            let p: Page<Alarm> = serde_json::from_value(v).unwrap_or(Page { total: 0, items: vec![] });
            let total = p.total;
            view! {
                <>
                    <table class="tbl">
                        <thead><tr><th>"级别"</th><th>"时间"</th><th>"设备"</th><th>"采集组"</th><th>"点位"</th><th>"值"</th><th>"消息"</th><th>"状态"</th><th>"操作"</th></tr></thead>
                        <tbody>
                            <For each=move || p.items.clone() key=|a| row_key(a.id, a) let:a>
                                <AlarmRow a list />
                            </For>
                        </tbody>
                    </table>
                    <Pagination total=move || total page size=50 />
                </>
            }
            .into_any()
        }
        Some(Err(e)) => view! { <div class="empty">{e.msg}</div> }.into_any(),
        None => view! { <div class="empty"><span class="spin" /></div> }.into_any(),
    }
}

#[component]
fn RulesList(points: LocalResource<Result<Page<Point>, crate::api::ApiErr>>, devices: LocalResource<Result<Vec<Device>, crate::api::ApiErr>>, groups: LocalResource<Result<Vec<Group>, crate::api::ApiErr>>) -> impl IntoView {
    let rules = LocalResource::new(|| Api::get::<Vec<AlarmRule>>("/alarm-rules"));
    view! {
        <>
            <table class="tbl">
                <thead><tr><th>"级别"</th><th>"设备"</th><th>"采集组"</th><th>"点位"</th><th>"条件"</th><th>"持续"</th><th>"状态"</th><th>"操作"</th></tr></thead>
                <tbody>
                    <For each=move || rules.get().and_then(|r| r.ok()).unwrap_or_default() key=|r| row_key(r.id, r) let:r>
                        <RuleRow r rules />
                    </For>
                </tbody>
            </table>
        </>
    }
}

#[component]
fn AlarmRow(a: Alarm, list: LocalResource<Result<Json, crate::api::ApiErr>>) -> impl IntoView {
    let a = RwSignal::new(a);
    let ack = move |_| {
        let a = a.get();
        spawn_local(async move { match Api::post_json::<Json>(&format!("/alarms/{}/ack", a.id), json!({})).await { Ok(_) => list.refetch(), Err(e) => toast("err", &e.msg) } })
    };
    view! {
        <tr>
            <td><Tag text=move || level_label(&a.get().level) level=level_tag(&a.with(|a| a.level.clone())) /></td>
            <td class="mono">{move || short_ts(&a.get().triggered_at)}</td>
            <td>{move || a.get().device_name}</td><td>{move || a.get().group_name}</td><td>{move || a.get().point_name}</td>
            <td class="val">{move || a.get().value.as_ref().map(fmt_json).unwrap_or_else(|| "—".into())}</td>
            <td>{move || a.get().message}</td>
            <td>{move || if a.get().cleared_at.is_some() { "已恢复" } else { "触发中" }}</td>
            <td class="ops"><button class="btn link" on:click=ack>{move || if a.get().acked_at.is_some() { "已确认" } else { "确认" }}</button></td>
        </tr>
    }
}

#[component]
fn RuleRow(r: AlarmRule, rules: LocalResource<Result<Vec<AlarmRule>, crate::api::ApiErr>>) -> impl IntoView {
    let r = RwSignal::new(r);
    let del = move |_| {
        let r = r.get();
        if confirm("删除这条规则？") {
            spawn_local(async move { match Api::delete::<Json>(&format!("/alarm-rules/{}", r.id)).await { Ok(_) => rules.refetch(), Err(e) => toast("err", &e.msg) } })
        }
    };
    view! {
        <tr>
            <td><Tag text=move || level_label(&r.get().level) level=level_tag(&r.with(|r| r.level.clone())) /></td>
            <td>{move || r.get().device_name}</td><td>{move || r.get().group_name}</td><td>{move || r.get().point_name}</td>
            <td>{move || cond_text(&r.get())}</td>
            <td>{move || if r.get().for_ms == 0 { "立即".to_string() } else { format!("{} ms", r.get().for_ms) }}</td>
            <td>{move || if r.get().enabled { "启用" } else { "停用" }}</td>
            <td class="ops"><button class="btn link danger" on:click=del>"删除"</button></td>
        </tr>
    }
}

fn cond_text(r: &AlarmRule) -> String {
    match (r.min, r.max) {
        (Some(a), Some(b)) => format!("{a} ≤ x ≤ {b}"),
        (Some(a), None) => format!("x ≥ {a}"),
        (None, Some(b)) => format!("x ≤ {b}"),
        _ => "—".into(),
    }
}

fn level_label(l: &str) -> String {
    match l { "info" => "提示", "critical" => "严重", _ => "警告" }.into()
}
fn level_tag(l: &str) -> &'static str {
    match l { "info" => "info", "critical" => "crit", _ => "warn" }
}
fn short_ts(ts: &str) -> String {
    ts.get(0..19).map(|s| s.replace('T', " ")).unwrap_or_else(|| ts.to_string())
}

#[component]
fn RuleForm(open: RwSignal<bool>, points: LocalResource<Result<Page<Point>, crate::api::ApiErr>>, groups: LocalResource<Result<Vec<Group>, crate::api::ApiErr>>, devices: LocalResource<Result<Vec<Device>, crate::api::ApiErr>>, list: LocalResource<Result<Json, crate::api::ApiErr>>) -> impl IntoView {
    let device = RwSignal::new(String::new());
    let group = RwSignal::new(String::new());
    let point = RwSignal::new(String::new());
    let level = RwSignal::new("warning".to_string());
    let min = RwSignal::new(String::new());
    let max = RwSignal::new(String::new());
    let for_ms = RwSignal::new("0".to_string());
    let message = RwSignal::new(String::new());
    let err = RwSignal::new(None::<String>);
    Effect::new(move |_| { if open.get() { err.set(None); } });
    let groups_of = Memo::new(move |_| {
        let d = device.get();
        groups.get().and_then(|r| r.ok()).unwrap_or_default().into_iter().filter(|g| d.is_empty() || g.device_id.to_string() == d).collect::<Vec<_>>()
    });
    let points_of = Memo::new(move |_| {
        let g = group.get();
        points.get().and_then(|r| r.ok()).map(|p| p.items).unwrap_or_default().into_iter().filter(|p| g.is_empty() || p.group_id.to_string() == g).collect::<Vec<_>>()
    });
    let save = move |_| {
        if point.get().is_empty() {
            err.set(Some("请选择点位".into()));
            return;
        }
        if min.get().trim().is_empty() && max.get().trim().is_empty() {
            err.set(Some("上下限至少填一个".into()));
            return;
        }
        let body = json!({
            "pointId": point.get().parse::<i64>().unwrap_or(0), "level": level.get(),
            "min": min.get().trim().parse::<f64>().ok(), "max": max.get().trim().parse::<f64>().ok(),
            "forMs": for_ms.get().parse::<i64>().unwrap_or(0), "message": if message.get().trim().is_empty() { Json::Null } else { json!(message.get()) }, "enabled": true
        });
        spawn_local(async move {
            match Api::post_json::<Json>("/alarm-rules", body).await {
                Ok(_) => {
                    toast("ok", "规则已添加");
                    open.set(false);
                    list.refetch();
                }
                Err(e) => err.set(Some(e.msg)),
            }
        });
    };
    view! {
        <Dialog open title="新增规则".to_string() size="sm" footer=Arc::new(move || view! {
            <button class="btn primary" on:click=save>"保存"</button>
            <button class="btn" on:click=move |_| open.set(false)>"取消"</button>
        }.into_any())>
            <div class="form-grid">
                <Field label="设备" required=true class="span2">
                    <select class="select" prop:value=move || device.get() on:change=move |e| { device.set(event_target_value(&e)); group.set(String::new()); point.set(String::new()); }>
                        <option value="">"请选择"</option>
                        <For each=move || devices.get().and_then(|r| r.ok()).unwrap_or_default() key=|d| d.id let:d><option value=d.id.to_string()>{d.name}</option></For>
                    </select>
                </Field>
                <Field label="采集组" required=true class="span2">
                    <select class="select" prop:value=move || group.get() on:change=move |e| { group.set(event_target_value(&e)); point.set(String::new()); }>
                        <option value="">"请选择"</option>
                        <For each=move || groups_of.get() key=|g| g.id let:g><option value=g.id.to_string()>{g.name}</option></For>
                    </select>
                </Field>
                <Field label="点位" required=true class="span2">
                    <select class="select" prop:value=move || point.get() on:change=move |e| point.set(event_target_value(&e))>
                        <option value="">"请选择"</option>
                        <For each=move || points_of.get() key=|p| p.id let:p><option value=p.id.to_string()>{p.name} " (" {p.address} ")"</option></For>
                    </select>
                </Field>
                <Field label="级别">
                    <select class="select" prop:value=move || level.get() on:change=move |e| level.set(event_target_value(&e))>
                        <option value="info">"提示"</option><option value="warning">"警告"</option><option value="critical">"严重"</option>
                    </select>
                </Field>
                <Field label="持续时间 (ms)" help="越限持续这么久才触发，0 = 立即"><NumInput value=for_ms /></Field>
                <Field label="下限"><NumInput value=min placeholder="不限则留空" /></Field>
                <Field label="上限"><NumInput value=max placeholder="不限则留空" /></Field>
                <Field label="消息模板" class="span2"><TextInput value=message placeholder="留空自动生成：设备.采集组.点位 = 值 越限 [a, b]" /></Field>
            </div>
            {move || err.get().map(|e| view! { <div class="err mt8">{e}</div> })}
        </Dialog>
    }
}

// ═══════════ 系统管理 ═══════════

#[component]
pub fn System() -> impl IntoView {
    let tab = RwSignal::new("basic".to_string());
    let info = LocalResource::new(|| async move { Api::get::<SystemInfo>("/system/info").await });
    let settings = LocalResource::new(|| Api::get::<BTreeMap<String, String>>("/settings"));
    view! {
        <div class="page">
            <div class="tabs">
                <For each=move || vec![("basic", "基本"), ("data", "数据"), ("about", "关于")] key=|t| t.0 let:t>
                    <button class=move || (tab.get() == t.0).then_some("active").unwrap_or("") on:click=move |_| tab.set(t.0.into())>{t.1}</button>
                </For>
            </div>
            {move || match tab.get().as_str() {
                "data" => view! { <DataTab info settings /> }.into_any(),
                "about" => view! { <AboutTab info /> }.into_any(),
                _ => view! { <BasicTab settings info /> }.into_any(),
            }}
        </div>
    }
}

#[component]
fn BasicTab(settings: LocalResource<Result<BTreeMap<String, String>, crate::api::ApiErr>>, info: LocalResource<Result<SystemInfo, crate::api::ApiErr>>) -> impl IntoView {
    let site_title = RwSignal::new(String::new());
    let log_level = RwSignal::new("info".to_string());
    let center_url = RwSignal::new(String::new());
    Effect::new(move |_| {
        if let Some(Ok(s)) = settings.get() {
            site_title.set(s.get("siteTitle").cloned().unwrap_or_default());
            log_level.set(s.get("logLevel").cloned().unwrap_or_else(|| "info".into()));
            center_url.set(s.get("pluginCenterUrl").cloned().unwrap_or_default());
        }
    });
    let save = move |_| {
        let v = json!({"siteTitle": site_title.get(), "logLevel": log_level.get(), "pluginCenterUrl": center_url.get()});
        spawn_local(async move {
            match Api::put_json::<Json>("/settings", v).await {
                Ok(_) => toast("ok", "已保存"),
                Err(e) => toast("err", &e.msg),
            }
        });
    };
    view! {
        <div style="max-width:640px">
            <div class="form-grid">
                <Field label="站点名称"><TextInput value=site_title placeholder="LotusBridge 边缘计算器" /></Field>
                <Field label="日志级别" help="debug / info / warn / error">
                    <select class="select" prop:value=move || log_level.get() on:change=move |e| log_level.set(event_target_value(&e))>
                        <option value="debug">"debug"</option><option value="info">"info"</option><option value="warn">"warn"</option><option value="error">"error"</option>
                    </select>
                </Field>
                <div class="span2"><Field label="插件中心地址" help="留空用默认地址；内网可填镜像的 index.json 地址"><TextInput value=center_url placeholder="https://raw.githubusercontent.com/dingdaoyi/lotus-plugins/main/index.json" /></Field></div>
            </div>
            <div class="mt16"><button class="btn primary" on:click=save>"保存"</button></div>
            <PasswordForm info />
            <div class="muted mt16">"用户名与登录过期时间在 lotus.toml 的 [auth] 或环境变量 LOTUS_AUTH__* 中配置，改后重启生效；密码在此修改，立即生效。"</div>
        </div>
    }
}

#[component]
fn PasswordForm(info: LocalResource<Result<SystemInfo, crate::api::ApiErr>>) -> impl IntoView {
    let old = RwSignal::new(String::new());
    let new = RwSignal::new(String::new());
    let again = RwSignal::new(String::new());
    let save = move |_| {
        if new.get() != again.get() {
            toast("err", "两次输入的新密码不一致");
            return;
        }
        let (o, n) = (old.get(), new.get());
        spawn_local(async move {
            match Api::put_json::<Json>("/auth/password", json!({"oldPassword": o, "newPassword": n})).await {
                Ok(_) => { toast("ok", "密码已修改"); old.set(String::new()); new.set(String::new()); again.set(String::new()); info.refetch(); }
                Err(e) => toast("err", &e.msg),
            }
        });
    };
    view! {
        <h4 class="mt16">"修改密码"</h4>
        <Show when=move || info.get().and_then(|r| r.ok()).map(|i| i.default_password).unwrap_or(false)>
            <div class="err" style="margin-bottom:8px">"仍在使用默认密码 admin / admin，请立即修改"</div>
        </Show>
        <div class="form-grid">
            <Field label="旧密码" required=true><TextInput value=old r#type="password" /></Field>
            <Field label="新密码" required=true help="至少 6 位"><TextInput value=new r#type="password" /></Field>
            <Field label="确认新密码" required=true><TextInput value=again r#type="password" /></Field>
        </div>
        <div class="mt8"><button class="btn" on:click=save>"修改密码"</button></div>
    }
}

#[component]
fn DataTab(info: LocalResource<Result<SystemInfo, crate::api::ApiErr>>, settings: LocalResource<Result<BTreeMap<String, String>, crate::api::ApiErr>>) -> impl IntoView {
    let _ = settings;
    let export = move |_| {
        spawn_local(async move {
            match Api::get::<Json>("/config/export").await {
                Ok(v) => {
                    let blob = leptos::web_sys::Blob::new_with_u8_slice_sequence(&wasm_bindgen::JsValue::from_str(&v.to_string())).unwrap();
                    let url = leptos::web_sys::Url::create_object_url_with_blob(&blob).unwrap();
                    let a = document().create_element("a").unwrap();
                    a.set_attribute("href", &url).unwrap();
                    a.set_attribute("download", "lotus-bridge-config.json").unwrap();
                    a.dyn_ref::<leptos::web_sys::HtmlElement>().unwrap().click();
                    let _ = leptos::web_sys::Url::revoke_object_url(&url);
                }
                Err(e) => toast("err", &e.msg),
            }
        });
    };
    let import_content = RwSignal::new(String::new());
    let import_name = RwSignal::new(String::new());
    let do_import = move |_| {
        let txt = import_content.get();
        if !confirm("导入会覆盖当前全部配置（设备/采集组/点位/转发/规则/插件），继续？") {
            return;
        }
        spawn_local(async move {
            match Api::post_json::<Json>("/config/import", serde_json::from_str(&txt).unwrap_or(Json::Null)).await {
                Ok(_) => toast("ok", "导入成功"),
                Err(e) => toast("err", &e.msg),
            }
        });
    };
    view! {
        <div style="max-width:720px">
            <div class="card">
                <div class="fields" style="grid-template-columns:1fr 1fr;padding:16px">
                    <For each=move || info.get().and_then(|r| r.ok()).map(|i| i.counts).unwrap_or_default() key=|kn| kn.0.clone() let:kn>
                        <span>{label_of(&kn.0)}</span><b>{kn.1}</b>
                    </For>
                    <span>"数据库大小"</span><b>{move || info.get().and_then(|r| r.ok()).map(|i| format!("{} KB", i.db_size / 1024)).unwrap_or_default()}</b>
                </div>
            </div>
            <div class="mt16 row"><button class="btn" on:click=export>"⤓ 导出配置"</button></div>
            <div class="mt16">
                <div class="field"><label>"导入配置"</label>
                    <input type="file" accept=".json" on:change=move |e| {
                        let input = event_target::<leptos::web_sys::HtmlInputElement>(&e);
                        if let Some(f) = input.files().and_then(|l| l.item(0)) {
                            import_name.set(f.name());
                            read_file_text(f, move |t| import_content.set(t));
                        }
                    } />
                    <span class="help">{move || import_name.get()}</span>
                </div>
                <button class="btn danger mt8" on:click=do_import disabled=move || import_content.get().is_empty()>"导入并覆盖"</button>
            </div>
        </div>
    }
}

fn label_of(k: &str) -> &'static str {
    match k { "device" => "设备", "point_group" => "采集组", "point" => "点位", "sink" => "转发应用", "sink_group" => "转发绑定", "alarm_rule" => "告警规则", "plugin" => "插件", _ => "其他" }
}

#[component]
fn AboutTab(info: LocalResource<Result<SystemInfo, crate::api::ApiErr>>) -> impl IntoView {
    view! {
        <div class="kv" style="max-width:520px">
            <span class="k">"版本"</span><span class="v">{move || info.get().and_then(|r| r.ok()).map(|i| i.version).unwrap_or_default()}</span>
            <span class="k">"平台"</span><span class="v">{move || info.get().and_then(|r| r.ok()).map(|i| format!("{} / {}", i.os, i.arch)).unwrap_or_default()}</span>
            <span class="k">"运行时长"</span><span class="v">{move || info.get().and_then(|r| r.ok()).map(|i| fmt_dur(i.uptime_sec)).unwrap_or_default()}</span>
            <span class="k">"已注册协议"</span><span class="v">{move || info.get().and_then(|r| r.ok()).map(|i| i.protocols.join(", ")).unwrap_or_default()}</span>
            <span class="k">"监听端口"</span><span class="v">{move || info.get().and_then(|r| r.ok()).map(|i| i.port.to_string()).unwrap_or_default()}</span>
            <span class="k">"数据库"</span><span class="v mono">{move || info.get().and_then(|r| r.ok()).map(|i| format!("{} ({} KB)", i.db_path, i.db_size / 1024)).unwrap_or_default()}</span>
            <span class="k">"插件中心"</span><span class="v mono" style="word-break:break-all">{move || info.get().and_then(|r| r.ok()).map(|i| i.plugin_center_url).unwrap_or_default()}</span>
            <span class="k">"点位历史"</span><span class="v">{move || info.get().and_then(|r| r.ok()).map(|i| format!("每点位内存保留 {} 条，重启清零", i.history_cap_per_point)).unwrap_or_default()}</span>
            <span class="k">"告警保留"</span><span class="v">{move || info.get().and_then(|r| r.ok()).map(|i| format!("{} 天", i.alarm_retention_days)).unwrap_or_default()}</span>
            <span class="k">"项目"</span><span class="v"><a href="https://github.com/dingdaoyi/LotusBridge" target="_blank" style="color:var(--primary)">"github.com/dingdaoyi/LotusBridge"</a></span>
        </div>
    }
}

fn fmt_dur(s: i64) -> String {
    let (d, h, m) = (s / 86400, s % 86400 / 3600, s % 3600 / 60);
    if d > 0 { format!("{d} 天 {h} 小时") } else if h > 0 { format!("{h} 小时 {m} 分") } else { format!("{m} 分") }
}
