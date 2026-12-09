//! 向南链接：设备卡片 → 采集组 → 点位。
use crate::model::*;
use crate::ui::*;
use crate::{api::Api, ws, ws::Live};
use leptos::prelude::*;
use wasm_bindgen_futures::spawn_local;
use leptos_router::{components::*, hooks::*, path, NavigateOptions};
use serde::Deserialize;
use serde_json::{json, Value as Json};
use std::collections::HashMap;
use std::sync::Arc;

type LiveStatus = HashMap<i64, (String, Option<String>)>;

// ═══════════ 设备列表 ═══════════

#[component]
pub fn Devices() -> impl IntoView {
    let protocols = LocalResource::new(|| Api::get::<Vec<ProtocolMeta>>("/protocols"));
    let devices = LocalResource::new(|| Api::get::<Vec<Device>>("/devices"));
    let status = RwSignal::new(LiveStatus::new());
    Effect::new(move |_| match ws::last().get() {
        Some(Live::Status { device_id, state, reason }) => status.update(|m| {
            m.insert(device_id, (state, reason));
        }),
        _ => {}
    });
    Effect::new(move |_| {
        devices.get();
        status.set(HashMap::new());
    });
    let q = RwSignal::new(String::new());
    let fproto = RwSignal::new(String::new());
    let list = Memo::new(move |_| {
        let (q, fp) = (q.get().trim().to_string(), fproto.get());
        devices.get().and_then(|r| r.ok()).unwrap_or_default().into_iter().filter(|d| (q.is_empty() || d.name.contains(&q)) && (fp.is_empty() || d.protocol == fp)).collect::<Vec<_>>()
    });
    let show_form = RwSignal::new(false);
    let editing = RwSignal::new(None::<Device>);
    view! {
        <div class="page">
            <div class="toolbar">
                <select class="select w220" on:change=move |e| fproto.set(event_target_value(&e))>
                    <option value="">"选择协议类型"</option>
                    <For each=move || protocols.get().and_then(|r| r.ok()).unwrap_or_default() key=|p| p.name.clone() let:p>
                        <option value=p.name.clone()>{p.label}</option>
                    </For>
                </select>
                <TextInput value=q placeholder="设备名称" />
                <button class="btn primary" on:click=move |_| devices.refetch()>"🔍 查询"</button>
                <button class="btn primary" on:click=move |_| { editing.set(None); show_form.set(true); }>"＋ 新增"</button>
            </div>
            <div class="cards">
                <For each=move || list.get() key=|d| d.id let:d>
                    <DeviceCard d devices status editing show_form />
                </For>
            </div>
            <Show when=move || devices.get().and_then(|r| r.ok()).map_or(false, |v| v.is_empty())>
                <div class="empty">"还没有设备，点「新增」接入第一个设备"</div>
            </Show>
            <div class="pager"><span>{move || format!("共 {} 条", list.get().len())}</span></div>
            <DeviceForm open=show_form editing devices />
        </div>
    }
}

#[component]
fn DeviceCard(d: Device, devices: LocalResource<Result<Vec<Device>, crate::api::ApiErr>>, status: RwSignal<LiveStatus>, editing: RwSignal<Option<Device>>, show_form: RwSignal<bool>) -> impl IntoView {
    let d = RwSignal::new(d);
    let st = Memo::new(move |_| {
        let dev = d.get();
        if !dev.enabled {
            return ("disabled".into(), None);
        }
        status.with(|m| m.get(&dev.id).cloned()).unwrap_or((dev.status, dev.reason))
    });
    let online = Memo::new(move |_| matches!(st.get().0.as_str(), "online" | "connecting"));
    let tag = Memo::new(move |_| status_tag(&st.get().0));
    let navigate = use_navigate();
    let navigate2 = navigate.clone();
    let toggle = move |_| {
        let d = d.get();
        spawn_local(async move {
            let body = json!({"name": d.name, "protocol": d.protocol, "config": d.config, "enabled": !d.enabled});
            match Api::put_json::<Device>(&format!("/devices/{}", d.id), body).await {
                Ok(_) => devices.refetch(),
                Err(e) => toast("err", &e.msg),
            }
        })
    };
    let edit = move |_| {
        editing.set(Some(d.get()));
        show_form.set(true);
    };
    let del = move |_| {
        let d = d.get();
        if !confirm_msg("删除设备", &d.name, "及其全部采集组和点位？") {
            return;
        }
        spawn_local(async move {
            match Api::delete::<Json>(&format!("/devices/{}", d.id)).await {
                Ok(_) => {
                    toast("ok", "已删除");
                    devices.refetch()
                }
                Err(e) => toast("err", &e.msg),
            }
        })
    };
    let art = Memo::new(move |_| match st.get().0.as_str() {
        "online" | "connecting" | "unknown" if d.get().enabled => "/art/device-online.png",
        "error" => "/art/device-error.png",
        _ => "/art/device-offline.png",
    });
    view! {
        <div class=move || format!("card dev {}", if online.get() { "on" } else if st.get().0 == "error" { "err" } else { "off" })>
            <div class="art-col">
                <span class="st">{move || tag.with(|t| t.0.to_string())}</span>
                <img class="art" src=move || art.get() alt="" />
            </div>
            <div class="info">
                <div class="name">{move || d.get().name}</div>
                <div class="kv">
                    <span>"使用插件："</span><b>{move || d.get().protocol}</b>
                    <span>"超时："</span><b>{move || d.with(|d| d.config.get("timeoutMs").map(fmt_json).unwrap_or_else(|| "—".into()))}</b>
                </div>
                <div class="stats">
                    <div class="stat"><div class="n">{move || d.get().point_count}</div><div class="l">"点位数"</div></div>
                    <div class="stat"><div class="n">{move || d.get().group_count}</div><div class="l">"采集组数"</div></div>
                </div>
            </div>
            {move || st.get().1.filter(|_| !online.get()).map(|r| view! { <div class="reason">{r}</div> })}
            <div class="actions">
                <button on:click=toggle>{move || if d.get().enabled { "断开" } else { "启动" }}</button><i />
                <button on:click=edit>"编辑"</button><i />
                <button on:click=move |_| navigate2("/alarms", NavigateOptions::default())>"数据统计"</button><i />
                <button on:click=move |_| navigate(&format!("/devices/{}/groups", d.get().id), NavigateOptions::default())>"采集组管理"</button><i />
                <button class="danger" on:click=del>"删除"</button>
            </div>
        </div>
    }
}

#[component]
fn GroupRow(g: Group, groups: LocalResource<Result<Vec<Group>, crate::api::ApiErr>>, editing: RwSignal<Option<Group>>, show_form: RwSignal<bool>) -> impl IntoView {
    let g = RwSignal::new(g);
    let navigate = use_navigate();
    view! {
        <tr>
            <td>{move || g.get().name}</td>
            <td class="num">{move || g.get().point_count}</td>
            <td>{move || g.get().interval_ms} " ms"</td>
            <td class="ops">
                <button class="btn link" on:click=move |_| navigate(&format!("/groups/{}/points", g.get().id), NavigateOptions::default())>"点位列表"</button>
                <button class="btn link" on:click=move |_| { editing.set(Some(g.get())); show_form.set(true); }>"编辑"</button>
                <button class="btn link danger" on:click=move |_| {
                    let g = g.get();
                    if confirm_msg("删除采集组", &g.name, "及其点位？") {
                        spawn_local(async move { match Api::delete::<Json>(&format!("/groups/{}", g.id)).await { Ok(_) => groups.refetch(), Err(e) => toast("err", &e.msg) } });
                    }
                }>"删除"</button>
            </td>
        </tr>
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LiveSample {
    value: Option<Json>,
    error: Option<String>,
    ts: Option<String>,
}

#[component]
fn PointRow(p: Point, cols: Memo<Vec<PointCol>>, live: RwSignal<HashMap<i64, LiveSample>>, points: LocalResource<Result<Page<Point>, crate::api::ApiErr>>, editing: RwSignal<Option<Point>>, show_batch: RwSignal<bool>, writing: RwSignal<Option<Point>>, history: RwSignal<Option<Point>>) -> impl IntoView {
    let p = RwSignal::new(p);
    view! {
        <tr>
            <td>{move || p.with(|p| p.name.clone())}</td>
            <For each=move || cols.get() key=|c| c.key.clone() let:c>
                <PointCell p key=c.key />
            </For>
            <td><button class="btn link val" title="查看最近数据" on:click=move |_| history.set(Some(p.get()))><LiveCell point_id=move || p.with(|p| p.id) initial=p.with(|p| (p.value.clone(), p.error.clone())) live /></button></td>
            <td class="ops">
                <Show when=move || p.with(|p| p.rw != "r")>
                    <button class="btn link" on:click=move |_| writing.set(Some(p.get()))>"写入"</button>
                </Show>
                <button class="btn link" on:click=move |_| { editing.set(Some(p.get())); show_batch.set(true); }>"编辑"</button>
                <button class="btn link danger" on:click=move |_| {
                    let p = p.get();
                    if confirm_msg("删除点位", &p.name, "？") {
                        spawn_local(async move { match Api::delete::<Json>(&format!("/points/{}", p.id)).await { Ok(_) => points.refetch(), Err(e) => toast("err", &e.msg) } });
                    }
                }>"删除"</button>
            </td>
        </tr>
    }
}

#[component]
fn PointCell(p: RwSignal<Point>, #[prop(into)] key: String) -> impl IntoView {
    let cls = if key.starts_with("decode.") || key == "address" { "mono" } else { "" };
    view! { <td class=cls>{move || p.with(|p| point_cell(p, &key))}</td> }
}

/// Columns a point shows for a protocol: the protocol's declared ones, or the minimal fallback.
fn point_cols(proto: Option<&ProtocolMeta>) -> Vec<PointCol> {
    match proto {
        Some(p) if !p.point_columns.is_empty() => {
            let mut c = p.point_columns.clone();
            c.push(PointCol { key: "rw".into(), label: "属性".into(), widget: "select".into() });
            c
        }
        _ => vec![
            PointCol { key: "address".into(), label: "标识".into(), widget: "input".into() },
            PointCol { key: "unit".into(), label: "单位".into(), widget: "input".into() },
            PointCol { key: "rw".into(), label: "属性".into(), widget: "select".into() },
        ],
    }
}

fn point_cell(p: &Point, key: &str) -> String {
    match key {
        "address" => p.address.clone(),
        "unit" => p.unit.clone().unwrap_or_default(),
        "description" => p.description.clone().unwrap_or_default(),
        "rw" => rw_label(&p.rw).to_string(),
        k => k.strip_prefix("decode.").and_then(|f| p.decode.get(f)).map(fmt_json).unwrap_or_default(),
    }
}

/// JSON-Schema property behind a column key (`decode.scale` → `properties.scale`).
fn col_schema(proto: Option<&ProtocolMeta>, key: &str) -> Option<Json> {
    let field = key.strip_prefix("decode.")?;
    proto?.decode_schema.get("properties")?.get(field).cloned()
}

/// Coerce a form string to the schema's type.
fn coerce(proto: Option<&ProtocolMeta>, key: &str, raw: &str) -> Json {
    let ty = col_schema(proto, key).and_then(|s| s.get("type").and_then(Json::as_str).map(String::from)).unwrap_or_else(|| "string".into());
    match ty.as_str() {
        "integer" => raw.trim().parse::<i64>().map(|v| json!(v)).unwrap_or(Json::Null),
        "number" => raw.trim().parse::<f64>().map(|v| json!(v)).unwrap_or(Json::Null),
        "boolean" => json!(matches!(raw.trim(), "true" | "1" | "on")),
        _ => json!(raw),
    }
}

fn set_json_path(v: &mut Json, key: &str, val: Json) {
    let mut cur = v;
    for (i, seg) in key.split('.').enumerate() {
        if i == key.split('.').count() - 1 {
            cur[seg] = val;
            break;
        }
        cur = &mut cur[seg];
    }
}

fn json_path(v: &Json, key: &str) -> Json {
    key.split('.').try_fold(v, |acc, seg| acc.get(seg)).cloned().unwrap_or(Json::Null)
}

/// 新增 / 编辑设备：基本信息 + 按协议 schema 动态渲染的配置 + 右侧插件说明。
#[component]
fn DeviceForm(open: RwSignal<bool>, editing: RwSignal<Option<Device>>, devices: LocalResource<Result<Vec<Device>, crate::api::ApiErr>>) -> impl IntoView {
    let protocols = LocalResource::new(|| Api::get::<Vec<ProtocolMeta>>("/protocols"));
    let name = RwSignal::new(String::new());
    let protocol = RwSignal::new(String::new());
    let config = RwSignal::new(json!({}));
    let enabled = RwSignal::new(true);
    let err = RwSignal::new(None::<String>);
    let busy = RwSignal::new(false);
    Effect::new(move |_| {
        if open.get() {
            match editing.get() {
                Some(d) => {
                    name.set(d.name.clone());
                    protocol.set(d.protocol.clone());
                    config.set(d.config.clone());
                    enabled.set(d.enabled);
                }
                None => {
                    name.set(String::new());
                    protocol.set(String::new());
                    config.set(json!({}));
                    enabled.set(true);
                }
            }
            err.set(None);
        }
    });
    // switching protocol resets config so defaults of the new schema apply
    Effect::new(move |_| {
        let _ = protocol.get();
        if open.get() && editing.with(|e| e.as_ref().map_or(true, |d| d.protocol != protocol.get())) {
            config.set(json!({}));
        }
    });
    let meta = Memo::new(move |_| protocols.get().and_then(|r| r.ok()).and_then(|l| l.into_iter().find(|p| p.name == protocol.get())));
    let title = Memo::new(move |_| editing.with(|e| e.is_some()).then_some("编辑设备").unwrap_or("新增设备").to_string());
    let has_doc = Memo::new(move |_| meta.with(|m| m.as_ref().map_or(false, |m| m.doc.title.is_some() || m.doc.body_md.is_some())));
    let save = move |_| {
        if name.get().trim().is_empty() {
            err.set(Some("请填写设备名称".into()));
            return;
        }
        if protocol.get().is_empty() {
            err.set(Some("请选择协议".into()));
            return;
        }
        busy.set(true);
        let (name, protocol, config, enabled, id) = (name.get().trim().to_string(), protocol.get(), config.get(), enabled.get(), editing.with(|e| e.as_ref().map(|d| d.id)));
        spawn_local(async move {
            let body = json!({"name": name, "protocol": protocol, "config": config, "enabled": enabled});
            let r = match id {
                Some(id) => Api::put_json::<Device>(&format!("/devices/{id}") , body).await.map(|_| ()),
                None => Api::post_json::<Device>("/devices", body).await.map(|_| ()),
            };
            busy.set(false);
            match r {
                Ok(()) => {
                    toast("ok", "已保存，1 秒内生效");
                    open.set(false);
                    devices.refetch();
                }
                Err(e) => err.set(Some(e.msg)),
            }
        });
    };
    let test = move |_| {
        busy.set(true);
        let (protocol, config) = (protocol.get(), config.get());
        spawn_local(async move {
            let r = Api::post_json::<Json>("/devices/test", json!({"protocol": protocol, "config": config})).await;
            busy.set(false);
            match r {
                Ok(_) => toast("ok", "连接成功"),
                Err(e) => toast("err", &e.msg),
            }
        });
    };
    view! {
        <Dialog open title=title footer=Arc::new(move || view! {
            <button class="btn" on:click=test disabled=move || busy.get()>"测试连接"</button>
            <button class="btn primary" on:click=save disabled=move || busy.get()>"保存"</button>
            <button class="btn" on:click=move |_| open.set(false)>"取消"</button>
        }.into_any())>
            <div class="cols">
                <div>
                    <div class="sec-title">"基础信息"</div>
                    <div class="form-grid">
                        <Field label="设备名称" required=true><TextInput value=name placeholder="请输入设备名称" /></Field>
                        <Field label="协议" required=true help="决定下方配置项和点位地址格式">
                            <select class="select" prop:value=move || protocol.get() on:change=move |e| protocol.set(event_target_value(&e))>
                                <option value="">"安装南向协议"</option>
                                <For each=move || protocols.get().and_then(|r| r.ok()).unwrap_or_default() key=|p| p.name.clone() let:p>
                                    <option value=p.name.clone()>{p.label}{move || (!p.builtin).then(|| " (插件)".to_string()).unwrap_or_default()}</option>
                                </For>
                            </select>
                        </Field>
                    </div>
                    <div class="sec-title mt16">"协议配置"</div>
                    <Show when=move || meta.with(|m| m.is_some()) fallback=|| view! { <div class="muted">"先选择协议"</div> }>
                        <SchemaForm schema=move || meta.with(|m| m.as_ref().map(|m| m.device_schema.clone()).unwrap_or(json!({}))) value=config />
                    </Show>
                    <div class="mt8"><label class="radio-row"><input type="checkbox" prop:checked=move || enabled.get() on:change=move |e| enabled.set(event_target_checked(&e)) />"启用"</label></div>
                    {move || err.get().map(|e| view! { <div class="err mt8">{e}</div> })}
                </div>
                <Show when=move || has_doc.get()>
                    <DocPanel doc=move || meta.with(|m| m.as_ref().map(|m| m.doc.clone()).unwrap_or_default()) />
                </Show>
            </div>
        </Dialog>
    }
}

// ═══════════ 采集组 ═══════════

#[component]
pub fn Groups() -> impl IntoView {
    let params = use_params_map();
    let device_id = Memo::new(move |_| params.with(|p| p.get("id").and_then(|s| s.parse::<i64>().ok())).unwrap_or(0));
    let device = LocalResource::new(move || { let id = device_id.get(); async move { Api::get::<Device>(&format!("/devices/{id}")).await } });
    let groups = LocalResource::new(move || { let id = device_id.get(); async move { Api::get::<Vec<Group>>(&format!("/groups?deviceId={id}")).await } });
    let show_form = RwSignal::new(false);
    let editing = RwSignal::new(None::<Group>);
    let navigate = use_navigate();
    view! {
        <div class="page">
            <div class="crumbs">
                <a href="/devices" class="cur">"向南链接"</a><span>"›"</span>
                <span>{move || device.get().and_then(|r| r.ok()).map(|d| d.name).unwrap_or_default()}</span><span>"›"</span>
                <span class="cur">"采集组管理"</span>
            </div>
            <div class="toolbar">
                <button class="btn primary" on:click=move |_| { editing.set(None); show_form.set(true); }>"＋ 新增"</button>
                <div class="spacer" />
            </div>
            <div class="tbl-wrap">
                <table class="tbl">
                    <thead><tr><th>"组名称"</th><th>"点位数"</th><th>"间隔"</th><th>"操作"</th></tr></thead>
                    <tbody>
                        <For each=move || groups.get().and_then(|r| r.ok()).unwrap_or_default() key=|g| g.id let:g>
                            <GroupRow g groups editing show_form />
                        </For>
                    </tbody>
                </table>
            </div>
            <GroupForm open=show_form editing device_id groups />
        </div>
    }
}

#[component]
fn GroupForm(open: RwSignal<bool>, editing: RwSignal<Option<Group>>, device_id: Memo<i64>, groups: LocalResource<Result<Vec<Group>, crate::api::ApiErr>>) -> impl IntoView {
    let name = RwSignal::new(String::new());
    let interval = RwSignal::new("5000".to_string());
    let timeout = RwSignal::new("3000".to_string());
    let enabled = RwSignal::new(true);
    let err = RwSignal::new(None::<String>);
    Effect::new(move |_| {
        if open.get() {
            match editing.get() {
                Some(g) => {
                    name.set(g.name.clone());
                    interval.set(g.interval_ms.to_string());
                    timeout.set(g.timeout_ms.to_string());
                    enabled.set(g.enabled);
                }
                None => {
                    name.set(String::new());
                    interval.set("5000".into());
                    timeout.set("3000".into());
                    enabled.set(true);
                }
            }
            err.set(None);
        }
    });
    let save = move |_| {
        if name.get().trim().is_empty() {
            err.set(Some("请填写组名称".into()));
            return;
        }
        let (name, enabled) = (name.get().trim().to_string(), enabled.get());
        let (interval, timeout) = (interval.get().trim().parse::<i64>().unwrap_or(0), timeout.get().trim().parse::<i64>().unwrap_or(0));
        if interval < 100 || timeout <= 0 {
            err.set(Some("采集间隔需 ≥100 ms，超时需 >0".into()));
            return;
        }
        let (id, dev) = (editing.with(|e| e.as_ref().map(|g| g.id)), device_id.get());
        spawn_local(async move {
            let body = json!({"deviceId": dev, "name": name, "intervalMs": interval, "timeoutMs": timeout, "enabled": enabled});
            let r = match id {
                Some(id) => Api::put_json::<Group>(&format!("/groups/{id}") , body).await.map(|_| ()),
                None => Api::post_json::<Group>("/groups", body).await.map(|_| ()),
            };
            match r {
                Ok(()) => {
                    toast("ok", "已保存");
                    open.set(false);
                    groups.refetch();
                }
                Err(e) => err.set(Some(e.msg)),
            }
        });
    };
    view! {
        <Dialog open title=move || editing.with(|e| e.is_some()).then_some("编辑采集组").unwrap_or("新增采集组").to_string() size="sm"
            footer=Arc::new(move || view! {
                <button class="btn primary" on:click=save>"保存"</button>
                <button class="btn" on:click=move |_| open.set(false)>"取消"</button>
            }.into_any())>
            <div class="form-grid">
                <Field label="组名称" required=true class="span2"><TextInput value=name placeholder="如 A区电表" /></Field>
                <Field label="采集间隔 (ms)" required=true help="每轮采集的周期，≥100"><NumInput value=interval /></Field>
                <Field label="超时 (ms)" required=true help="单轮读设备的最长等待"><NumInput value=timeout /></Field>
                <label class="radio-row"><input type="checkbox" prop:checked=move || enabled.get() on:change=move |e| enabled.set(event_target_checked(&e)) />"启用"</label>
            </div>
            {move || err.get().map(|e| view! { <div class="err mt8">{e}</div> })}
        </Dialog>
    }
}

// ═══════════ 点位 ═══════════

#[component]
pub fn Points() -> impl IntoView {
    let params = use_params_map();
    let group_id = Memo::new(move |_| params.with(|p| p.get("id").and_then(|s| s.parse::<i64>().ok())).unwrap_or(0));
    // one resource for group + device: avoids reading one LocalResource inside another's fetcher
    let ctx = LocalResource::new(move || {
        let id = group_id.get();
        async move {
            let group = Api::get::<Group>(&format!("/groups/{id}")).await.ok()?;
            let device = Api::get::<Device>(&format!("/devices/{}", group.device_id)).await.ok()?;
            Some((group, device))
        }
    });
    let group = Memo::new(move |_| ctx.get().flatten().map(|(g, _)| g));
    let device = Memo::new(move |_| ctx.get().flatten().map(|(_, d)| d));
    let page = RwSignal::new(1i64);
    let points = LocalResource::new(move || { let (g, p) = (group_id.get(), page.get()); async move { Api::get::<Page<Point>>(&format!("/points?groupId={g}&page={p}&size=50")).await } });
    let live = RwSignal::new(HashMap::<i64, LiveSample>::new());
    let ws_on = ws::live();
    Effect::new(move |_| match ws::last().get() {
        Some(Live::Batch(b)) if b.group_id == group_id.get() => live.update(|m| {
            for s in b.samples {
                m.insert(s.point_id, LiveSample { value: s.value, error: s.error, ts: s.ts });
            }
        }),
        _ => {}
    });
    let show_batch = RwSignal::new(false);
    let editing = RwSignal::new(None::<Point>);
    let writing = RwSignal::new(None::<Point>);
    let history = RwSignal::new(None::<Point>);
    let protocols = LocalResource::new(|| Api::get::<Vec<ProtocolMeta>>("/protocols"));
    let proto = Memo::new(move |_| {
        let name = device.get().map(|d| d.protocol).unwrap_or_default();
        protocols.get().and_then(|r| r.ok()).and_then(|l| l.into_iter().find(|p| p.name == name))
    });
    let cols = Memo::new(move |_| point_cols(proto.get().as_ref()));
    view! {
        <div class="page">
            <div class="crumbs">
                <a href="/devices">"向南链接"</a><span>"›"</span>
                <a href=move || format!("/devices/{}/groups", device.get().map(|d| d.id).unwrap_or(0))>{move || device.get().map(|d| d.name).unwrap_or_default()}</a><span>"›"</span>
                <span class="cur">{move || group.get().map(|g| g.name).unwrap_or_default()}</span><span>"›"</span>
                <span class="cur">"点位列表"</span>
            </div>
            <div class="toolbar">
                <button class="btn primary" on:click=move |_| show_batch.set(true)>"＋ 新增"</button>
                <span class=move || ws_on.get().then_some("tag ok").unwrap_or("tag off") style="margin-left:auto">{move || if ws_on.get() { "实时" } else { "未连接" }}</span>
            </div>
            <table class="tbl">
                <thead><tr>
                    <th>"点位名称"</th>
                    <For each=move || cols.get() key=|c| c.key.clone() let:c><th>{c.label.clone()}</th></For>
                    <th>"当前值"</th><th>"操作"</th>
                </tr></thead>
                <tbody>
                    <For each=move || points.get().and_then(|r| r.ok()).map(|p| p.items).unwrap_or_default() key=|p| p.id let:p>
                        <PointRow p cols live points editing show_batch writing history />
                    </For>
                </tbody>
            </table>
            <Pagination total=move || points.get().and_then(|r| r.ok()).map(|p| p.total).unwrap_or(0) page size=50 />
            <PointsForm open=show_batch editing group_id points cols proto />
            <WriteDialog point=writing points />
            <HistoryDialog point=history />
        </div>
    }
}

fn rw_label(rw: &str) -> &'static str {
    match rw {
        "w" => "写",
        "rw" => "读写",
        _ => "读",
    }
}

#[component]
fn LiveCell(#[prop(into)] point_id: Signal<i64>, #[prop(into)] initial: Signal<(Option<Json>, Option<String>)>, live: RwSignal<HashMap<i64, LiveSample>>) -> impl IntoView {
    move || {
        let s = live.with(|m| m.get(&point_id.get()).cloned());
        let (val, err) = match s {
            Some(s) if s.error.is_some() => (None, s.error),
            Some(s) => (s.value, None),
            None => initial.get(),
        };
        match err {
            Some(e) => view! { <span class="val err" title=e.clone()>{ format!("✕ {e}") }</span> }.into_any(),
            None => view! { <span class="val">{val.as_ref().map(fmt_json).unwrap_or_else(|| "—".into())}</span> }.into_any(),
        }
    }
}

#[derive(Clone)]
struct RowIn {
    id: u32,
    name: RwSignal<String>,
    rw: RwSignal<String>,
    /// form strings by column key (`address`, `unit`, `decode.type`, …)
    vals: RwSignal<Json>,
}

fn blank_row(cols: &[PointCol], proto: Option<&ProtocolMeta>) -> RowIn {
    let mut vals = json!({});
    for c in cols {
        if let Some(d) = col_schema(proto, &c.key).and_then(|s| s.get("default").cloned()) {
            set_json_path(&mut vals, &c.key, d);
        }
    }
    RowIn { id: next_id(), name: RwSignal::new(String::new()), rw: RwSignal::new("r".into()), vals: RwSignal::new(vals) }
}

fn row_from(p: &Point, cols: &[PointCol]) -> RowIn {
    let mut vals = json!({});
    for c in cols {
        set_json_path(&mut vals, &c.key, json!(point_cell(p, &c.key)));
    }
    RowIn { id: next_id(), name: RwSignal::new(p.name.clone()), rw: RwSignal::new(p.rw.clone()), vals: RwSignal::new(vals) }
}

#[component]
fn CellInput(vals: RwSignal<Json>, #[prop(into)] key: String, #[prop(into)] ph: String) -> impl IntoView {
    // untracked: a tracked read here would subscribe the dialog's render effect to `vals`,
    // and the effect below writing `vals` would then re-render the dialog on every keystroke
    let s = RwSignal::new(json_path(&vals.get_untracked(), &key).as_str().unwrap_or("").to_string());
    Effect::new(move |_| {
        let val = json!(s.get());
        vals.update(|v| set_json_path(v, &key, val));
    });
    view! { <TextInput value=s placeholder=ph sm=true /> }
}

#[component]
fn CellSelect(vals: RwSignal<Json>, #[prop(into)] key: String, options: Arc<Vec<String>>) -> impl IntoView {
    let k = key.clone();
    let cur = Memo::new(move |_| vals.with(|v| json_path(v, &k).as_str().unwrap_or("").to_string()));
    view! {
        <select class="select input sm" prop:value=move || cur.get() on:change=move |e| {
            let val = json!(event_target_value(&e));
            vals.update(|v| set_json_path(v, &key, val));
        }>
            <For each=move || (*options).clone() key=|o| o.clone() let:o><option value=o.clone()>{o.clone()}</option></For>
        </select>
    }
}

/// One protocol-declared cell of the batch form: select when the schema has an enum, else text.
#[component]
fn ProtoCell(vals: RwSignal<Json>, c: PointCol, proto: Memo<Option<ProtocolMeta>>) -> impl IntoView {
    let key = c.key.clone();
    let ks = key.clone();
    let schema = Memo::new(move |_| col_schema(proto.get().as_ref(), &ks));
    let options = Memo::new(move |_| {
        schema.get().and_then(|s| s.get("enum").and_then(Json::as_array).map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect())).unwrap_or_default()
    });
    let ph = Memo::new(move |_| schema.get().and_then(|s| s.get("description").and_then(Json::as_str).map(String::from)).unwrap_or_else(|| "请输入".into()));
    let ki = key.clone();
    let ksel = key.clone();
    view! {
        <Show when=move || c.widget == "select" fallback=move || view! { <CellInput vals key=ki.clone() ph=ph.get() /> }.into_any()>
            <CellSelect vals key=ksel.clone() options=Arc::new(options.get()) />
        </Show>
    }
}

/// One row of the batch form: name, then one cell per protocol column, then rw and ops.
#[component]
fn FormRow(r: RowIn, cols: Memo<Vec<PointCol>>, proto: Memo<Option<ProtocolMeta>>, rows: RwSignal<Vec<RowIn>>) -> impl IntoView {
    let fcols = Memo::new(move |_| cols.with(|c| c.iter().filter(|c| c.key != "rw").cloned().collect::<Vec<_>>()));
    view! {
        <tr>
            <td><TextInput value=r.name placeholder="请输入" sm=true /></td>
            <For each=move || fcols.get() key=|c| c.key.clone() let:c>
                <td><ProtoCell vals=r.vals c proto /></td>
            </For>
            <td>
                <select class="select input sm" prop:value=move || r.rw.get() on:change=move |e| r.rw.set(event_target_value(&e))>
                    <option value="r">"读"</option><option value="w">"写"</option><option value="rw">"读写"</option>
                </select>
            </td>
            <td class="ops"><button class="btn link danger" on:click=move |_| { let id = r.id; rows.update(|v| { if let Some(i) = v.iter().position(|x| x.id == id) { v.remove(i); } }); }>"删除"</button></td>
        </tr>
    }
}

#[derive(Clone, PartialEq, Deserialize)]
struct HistSample {
    ts: String,
    #[serde(default)]
    value: Option<Json>,
    #[serde(default)]
    error: Option<String>,
}

#[component]
fn HistRow(s: HistSample) -> impl IntoView {
    let (time, val) = (s.ts.get(11..19).unwrap_or(&s.ts).to_string(), match (&s.value, &s.error) {
        (Some(v), _) => fmt_json(v),
        (None, Some(e)) => format!("✕ {e}"),
        _ => "—".into(),
    });
    view! { <tr><td class="mono">{time}</td><td class="mono">{val}</td></tr> }
}

/// Trend + recent samples of one point (in-memory ring, newest last).
#[component]
fn HistoryDialog(point: RwSignal<Option<Point>>) -> impl IntoView {
    let open = RwSignal::new(false);
    let data = RwSignal::new(Vec::<HistSample>::new());
    Effect::new(move |_| {
        let Some(p) = point.get() else { return };
        open.set(true);
        data.set(vec![]);
        spawn_local(async move {
            let v = Api::get::<Json>(&format!("/points/{}/history?limit=500", p.id)).await.ok().and_then(|j| serde_json::from_value::<Vec<HistSample>>(j["samples"].clone()).ok()).unwrap_or_default();
            data.try_set(v);
        });
    });
    let nums = Memo::new(move |_| data.with(|d| d.iter().filter_map(|s| s.value.as_ref().and_then(Json::as_f64)).collect::<Vec<_>>()));
    let stats = Memo::new(move |_| {
        let n = nums.get();
        let (min, max) = n.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| (a.min(*v), b.max(*v)));
        let avg = if n.is_empty() { 0.0 } else { n.iter().sum::<f64>() / n.len() as f64 };
        (n.len(), min, max, avg)
    });
    // 900×200 polyline; a single sample sits mid-height
    let path = Memo::new(move |_| {
        let n = nums.get();
        let (len, min, max, _) = stats.get();
        let span = (max - min).abs();
        n.iter().enumerate().map(|(i, v)| {
            let x = if len <= 1 { 450.0 } else { 900.0 * i as f64 / (len - 1) as f64 };
            let y = if span < f64::EPSILON { 100.0 } else { 190.0 - 180.0 * (v - min) / span };
            format!("{x:.1},{y:.1}")
        }).collect::<Vec<_>>().join(" ")
    });
    let title = Signal::derive(move || point.with(|p| p.as_ref().map(|p| format!("{} · 最近数据", p.name)).unwrap_or_default()));
    let unit = move || point.with(|p| p.as_ref().and_then(|p| p.unit.clone())).unwrap_or_default();
    let rows = Memo::new(move |_| data.with(|d| d.iter().rev().take(50).cloned().collect::<Vec<_>>()));
    view! {
        <Dialog open title size="lg">
            <div class="muted" style="margin-bottom:8px">
                {move || { let (n, min, max, avg) = stats.get(); format!("共 {} 条 · 最小 {:.2} · 最大 {:.2} · 平均 {:.2} {}", n, min, max, avg, unit()) }}
            </div>
            <svg viewBox="0 0 900 200" width="100%" height="200" style="display:block">
                <polyline points=move || path.get() fill="none" stroke="var(--primary)" stroke-width="2" />
            </svg>
            <table class="tbl" style="margin-top:12px">
                <thead><tr><th>"时间"</th><th>"值"</th></tr></thead>
                <tbody>
                    <For each=move || rows.get() key=|s| s.ts.clone() let:s>
                        <HistRow s />
                    </For>
                </tbody>
            </table>
        </Dialog>
    }
}

/// 行内表格批量录入（「新增点位」弹窗），列由协议声明。
#[component]
fn PointsForm(open: RwSignal<bool>, editing: RwSignal<Option<Point>>, group_id: Memo<i64>, points: LocalResource<Result<Page<Point>, crate::api::ApiErr>>, cols: Memo<Vec<PointCol>>, proto: Memo<Option<ProtocolMeta>>) -> impl IntoView {
    let rows = RwSignal::new(Vec::<RowIn>::new());
    let err = RwSignal::new(None::<String>);
    Effect::new(move |_| {
        if open.get() {
            err.set(None);
            let (cols, proto) = (cols.get(), proto.get());
            let existing: Vec<Point> = editing.with(|e| e.iter().cloned().collect());
            rows.set(if existing.is_empty() {
                (0..3).map(|_| blank_row(&cols, proto.as_ref())).collect()
            } else {
                existing.iter().map(|p| row_from(p, &cols)).collect()
            });
        }
    });
    let add_row = move |_| {
        let (cols, proto) = (cols.get(), proto.get());
        rows.update(|v| v.push(blank_row(&cols, proto.as_ref())));
    };
    let save = move |_| {
        let gid = group_id.get();
        let (cols, proto) = (cols.get(), proto.get());
        let mut bad = None;
        let body_rows: Vec<Json> = rows.with(|r| {
            r.iter().filter(|r| !r.name.try_get().unwrap_or_default().trim().is_empty()).map(|r| {
                let mut b = json!({ "name": r.name.get(), "rw": r.rw.get() });
                for c in &cols {
                    let raw = r.vals.with(|v| json_path(v, &c.key).as_str().unwrap_or("").to_string());
                    set_json_path(&mut b, &c.key, coerce(proto.as_ref(), &c.key, &raw));
                }
                if b["address"].as_str().is_none_or(|s| s.trim().is_empty()) && bad.is_none() {
                    bad = Some(format!("「{}」的{}不能为空", b["name"].as_str().unwrap_or(""), cols.iter().find(|c| c.key == "address").map(|c| c.label.as_str()).unwrap_or("标识")));
                }
                if let Some(d) = b["decode"].as_object_mut() {
                    d.retain(|_, v| !v.is_null());
                }
                b
            }).collect()
        });
        if let Some(m) = bad {
            err.set(Some(m));
            return;
        }
        if body_rows.is_empty() {
            err.set(Some("至少填写一行".into()));
            return;
        }
        let edit_ids: Vec<i64> = editing.with(|e| e.iter().map(|p| p.id).collect());
        spawn_local(async move {
            let r = if edit_ids.is_empty() {
                Api::post_json::<Json>("/points/batch", json!({"groupId": gid, "points": body_rows})).await.map(|_| ())
            } else {
                let mut last = Ok(());
                for (id, b) in edit_ids.iter().zip(body_rows) {
                    last = Api::put_json::<Point>(&format!("/points/{id}"), json!({"groupId": gid, "name": b["name"], "address": b["address"], "rw": b["rw"], "unit": b["unit"], "decode": b["decode"]})).await.map(|_| ());
                    if last.is_err() {
                        break;
                    }
                }
                last
            };
            match r {
                Ok(()) => {
                    toast("ok", "已保存");
                    editing.set(None);
                    open.set(false);
                    points.refetch();
                }
                Err(e) => err.set(Some(e.msg)),
            }
        });
    };
    view! {
        <Dialog open title=move || editing.with(|e| e.is_some()).then_some("编辑点位").unwrap_or("新增点位").to_string() size="lg"
            footer=Arc::new(move || view! {
                <button class="btn primary" on:click=save>"保存"</button>
                <button class="btn" on:click=move |_| open.set(false)>"取消"</button>
            }.into_any())>
            <table class="tbl">
                <thead><tr>
                    <th>"*点位名称"</th>
                    <For each=move || cols.with(|c| c.iter().filter(|c| c.key != "rw").cloned().collect::<Vec<_>>()) key=|c| c.key.clone() let:c><th>{format!("*{}", c.label)}</th></For>
                    <th>"*属性"</th><th>"操作"</th>
                </tr></thead>
                <tbody>
                    <For each=move || rows.get() key=|r| r.id let:r>
                        <FormRow r cols proto rows />
                    </For>
                </tbody>
            </table>
            <div class="mt8"><button class="btn sm" on:click=add_row>"＋ 新增一行"</button></div>
            {move || err.get().map(|e| view! { <div class="err mt8">{e}</div> })}
        </Dialog>
    }
}

static ROW_ID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);
fn next_id() -> u32 {
    ROW_ID.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
}

#[component]
fn WriteDialog(point: RwSignal<Option<Point>>, points: LocalResource<Result<Page<Point>, crate::api::ApiErr>>) -> impl IntoView {
    let open = RwSignal::new(false);
    Effect::new(move |_| open.set(point.with(|p| p.is_some())));
    let value = RwSignal::new(String::new());
    Effect::new(move |_| {
        if point.with(|p| p.is_some()) {
            value.set(String::new());
        }
    });
    let write = move |_| {
        let Some(p) = point.get() else { return };
        let raw = value.get().trim().to_string();
        let v = if p.decode.get("type").and_then(Json::as_str).is_some_and(|t| matches!(t, "bool" | "bit")) {
            json!(matches!(raw.as_str(), "true" | "1" | "on"))
        } else if let Ok(i) = raw.parse::<i64>() {
            json!(i)
        } else if let Ok(f) = raw.parse::<f64>() {
            json!(f)
        } else {
            json!(raw)
        };
        spawn_local(async move {
            match Api::post_json::<Json>(&format!("/points/{}/value", p.id), json!({"value": v})).await {
                Ok(_) => {
                    toast("ok", "下发成功");
                    point.set(None);
                    points.refetch();
                }
                Err(e) => toast("err", &e.msg),
            }
        });
    };
    view! {
        <Dialog open title="写入点位".to_string() size="sm"
            footer=Arc::new(move || view! {
                <button class="btn primary" on:click=write>"下发"</button>
                <button class="btn" on:click=move |_| point.set(None)>"取消"</button>
            }.into_any())>
            <div class="kv">
                <span class="k">"点位"</span><span class="v">{move || point.with(|p| p.as_ref().map(|p| format!("{} ({})", p.name, p.address)).unwrap_or_default())}</span>
                <span class="k">"值"</span><TextInput value=value placeholder="数字 / true / false / 字符串" />
            </div>
        </Dialog>
    }
}
