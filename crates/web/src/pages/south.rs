//! 向南链接：设备卡片 → 分组 → 点位。
use crate::model::*;
use crate::ui::*;
use crate::{api::Api, ws, ws::Live};
use leptos::prelude::*;
use wasm_bindgen_futures::spawn_local;
use leptos_router::{components::*, hooks::*, path, NavigateOptions};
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
    let st = Memo::new(move |_| status.with(|m| m.get(&d.get().id).cloned()).unwrap_or_else(|| (d.get().status, d.get().reason)));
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
        if !confirm_msg("删除设备", &d.name, "及其全部分组和点位？") {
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
    // 切图：链接中=蓝色发光 / 已断开=灰色 / 错误=橙色（来自设计稿 images/）
    let art = Memo::new(move |_| match st.get().0.as_str() {
        "online" | "connecting" | "unknown" if d.get().enabled => "/art/device-online.png",
        "error" => "/art/device-error.png",
        _ => "/art/device-offline.png",
    });
    // 卡片 453×313：左列 142 宽（状态文字 + 142×109 插画），右列 x=182 起（名称 16 / 插件·延时 12 / 数字 30），底部分隔线 + 5 个文字链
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
                    <span>"QH延时："</span><b>{move || d.with(|d| d.config.get("timeoutMs").map(fmt_json).unwrap_or_else(|| "—".into()))}</b>
                </div>
                <div class="stats">
                    <div class="stat"><div class="n">{move || d.get().point_count}</div><div class="l">"点位数"</div></div>
                    <div class="stat"><div class="n">{move || d.get().group_count}</div><div class="l">"分组数"</div></div>
                </div>
            </div>
            {move || st.get().1.filter(|_| !online.get()).map(|r| view! { <div class="reason">{r}</div> })}
            <div class="actions">
                <button on:click=toggle>{move || if d.get().enabled { "断开" } else { "启动" }}</button><i />
                <button on:click=edit>"编辑"</button><i />
                <button on:click=move |_| navigate2("/alarms", NavigateOptions::default())>"数据统计"</button><i />
                <button on:click=move |_| navigate(&format!("/devices/{}/groups", d.get().id), NavigateOptions::default())>"分组管理"</button><i />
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
            <td>{move || if g.get().enabled { "启用" } else { "停用" }}</td>
            <td class="ops">
                <button class="btn link" on:click=move |_| navigate(&format!("/groups/{}/points", g.get().id), NavigateOptions::default())>"点位列表"</button>
                <button class="btn link" on:click=move |_| { editing.set(Some(g.get())); show_form.set(true); }>"编辑"</button>
                <button class="btn link danger" on:click=move |_| {
                    let g = g.get();
                    if confirm_msg("删除分组", &g.name, "及其点位？") {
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
fn PointRow(p: Point, live: RwSignal<HashMap<i64, LiveSample>>, points: LocalResource<Result<Page<Point>, crate::api::ApiErr>>, editing: RwSignal<Option<Point>>, show_batch: RwSignal<bool>, writing: RwSignal<Option<Point>>) -> impl IntoView {
    let p = RwSignal::new(p);
    view! {
        <tr>
            <td>{move || p.get().name}</td>
            <td class="mono">{move || p.get().address}</td>
            <td>{move || p.get().decode.get("type").and_then(Json::as_str).unwrap_or("—").to_string()}</td>
            <td class="num">{move || p.get().decode.get("scale").map(fmt_json).unwrap_or_else(|| "1".into())}</td>
            <td class="num">{move || p.get().decode.get("offset").map(fmt_json).unwrap_or_else(|| "0".into())}</td>
            <td>{move || rw_label(&p.get().rw)}</td>
            <td>{move || p.get().unit.unwrap_or_default()}</td>
            <td><LiveCell point_id=move || p.get().id initial=p.with(|p| (p.value.clone(), p.error.clone())) live /></td>
            <td class="ops">
                <Show when=move || p.get().rw != "r">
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
                    <div class="sec-title"><span class="n">1</span>"基本信息"</div>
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
                    <div class="sec-title mt16"><span class="n">2</span>"协议配置"</div>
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

// ═══════════ 分组 ═══════════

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
                <span class="cur">"分组管理"</span>
            </div>
            <div class="toolbar">
                <button class="btn primary" on:click=move |_| { editing.set(None); show_form.set(true); }>"＋ 新增"</button>
                <div class="spacer" />
            </div>
            <div class="tbl-wrap">
                <table class="tbl">
                    <thead><tr><th>"组名称"</th><th class="num">"点位数"</th><th>"采集间隔"</th><th>"状态"</th><th>"操作"</th></tr></thead>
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
        <Dialog open title=move || editing.with(|e| e.is_some()).then_some("编辑分组").unwrap_or("新增分组").to_string() size="sm"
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
    let group = LocalResource::new(move || { let id = group_id.get(); async move { Api::get::<Group>(&format!("/groups/{id}")).await } });
    let device = {
        let group = group.clone();
        LocalResource::new(move || { let d = group.get().and_then(|r| r.ok()).map(|g| g.device_id).unwrap_or(0); async move { Api::get::<Device>(&format!("/devices/{d}")).await } })
    };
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
    view! {
        <div class="page">
            <div class="crumbs">
                <a href="/devices">"向南链接"</a><span>"›"</span>
                <a href=move || format!("/devices/{}/groups", device.get().and_then(|r| r.ok()).map(|d| d.id).unwrap_or(0))>{move || device.get().and_then(|r| r.ok()).map(|d| d.name).unwrap_or_default()}</a><span>"›"</span>
                <span class="cur">{move || group.get().and_then(|r| r.ok()).map(|g| g.name).unwrap_or_default()}</span><span>"›"</span>
                <span class="cur">"点位列表"</span>
            </div>
            <div class="toolbar">
                <button class="btn primary" on:click=move |_| show_batch.set(true)>"＋ 新增"</button>
                <span class=move || ws_on.get().then_some("tag ok").unwrap_or("tag off") style="margin-left:auto">{move || if ws_on.get() { "实时" } else { "未连接" }}</span>
            </div>
            <table class="tbl">
                <thead><tr>
                    <th>"点位名称"</th><th>"节点编号"</th><th>"类型"</th><th class="num">"乘系数"</th><th class="num">"偏移"</th><th>"属性"</th><th>"单位"</th><th>"当前值"</th><th>"操作"</th>
                </tr></thead>
                <tbody>
                    <For each=move || points.get().and_then(|r| r.ok()).map(|p| p.items).unwrap_or_default() key=|p| p.id let:p>
                        <PointRow p live points editing show_batch writing />
                    </For>
                </tbody>
            </table>
            <Pagination total=move || points.get().and_then(|r| r.ok()).map(|p| p.total).unwrap_or(0) page size=50 />
            <PointsForm open=show_batch editing group_id points />
            <WriteDialog point=writing points />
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

#[derive(Clone, Default)]
struct RowIn {
    id: u32,
    name: RwSignal<String>,
    address: RwSignal<String>,
    ty: RwSignal<String>,
    rw: RwSignal<String>,
    scale: RwSignal<String>,
    unit: RwSignal<String>,
}

/// 行内表格批量录入（「新增点位」弹窗）。
#[component]
fn PointsForm(open: RwSignal<bool>, editing: RwSignal<Option<Point>>, group_id: Memo<i64>, points: LocalResource<Result<Page<Point>, crate::api::ApiErr>>) -> impl IntoView {
    let rows = RwSignal::new(Vec::<RowIn>::new());
    let err = RwSignal::new(None::<String>);
    Effect::new(move |_| {
        if open.get() {
            err.set(None);
            let existing: Vec<Point> = editing.with(|e| e.iter().cloned().collect());
            if existing.is_empty() {
                rows.set((0..3).map(|_| blank_row()).collect());
            } else {
                rows.set(existing.iter().map(|p| RowIn {
                    id: next_id(),
                    name: RwSignal::new(p.name.clone()),
                    address: RwSignal::new(p.address.clone()),
                    ty: RwSignal::new(p.decode.get("type").and_then(Json::as_str).unwrap_or("u16").to_string()),
                    rw: RwSignal::new(p.rw.clone()),
                    scale: RwSignal::new(p.decode.get("scale").map(fmt_json).unwrap_or_else(|| "1".into())),
                    unit: RwSignal::new(p.unit.clone().unwrap_or_default()),
                }).collect());
            }
        }
    });
    let save = move |_| {
        let gid = group_id.get();
        let body_rows: Vec<Json> = rows.with(|r| r.iter().filter(|r| !r.name.try_get().unwrap_or_default().trim().is_empty()).map(|r| json!({
            "name": r.name.get(), "address": r.address.get(), "rw": r.rw.get(), "unit": r.unit.get(),
            "decode": {"type": r.ty.get(), "scale": r.scale.get().parse::<f64>().unwrap_or(1.0)}
        })).collect());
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
                    <th>"*点位名称"</th><th>"*节点编号"</th><th>"*类型"</th><th>"*属性"</th><th>"乘系数"</th><th>"单位"</th><th></th>
                </tr></thead>
                <tbody>
                    <For each=move || rows.get() key=|r| r.id let:r>
                        <tr>
                            <td><TextInput value=r.name placeholder="请输入" sm=true /></td>
                            <td><TextInput value=r.address placeholder="如 3!100" sm=true /></td>
                            <td><select class="select input sm" prop:value=move || r.ty.get() on:change=move |e| r.ty.set(event_target_value(&e))>
                                <option value="u16">"u16"</option><option value="i16">"i16"</option><option value="u32">"u32"</option><option value="i32">"i32"</option>
                                <option value="f32">"f32"</option><option value="f64">"f64"</option><option value="bit">"bit"</option><option value="bool">"bool"</option><option value="string">"string"</option>
                            </select></td>
                            <td><select class="select input sm" prop:value=move || r.rw.get() on:change=move |e| r.rw.set(event_target_value(&e))>
                                <option value="r">"读"</option><option value="w">"写"</option><option value="rw">"读写"</option>
                            </select></td>
                            <td><TextInput value=r.scale placeholder="1" sm=true /></td>
                            <td><TextInput value=r.unit placeholder="如 ℃" sm=true /></td>
                            <td><button class="btn link danger" on:click=move |_| { let id = r.id; rows.update(|v| { if let Some(i) = v.iter().position(|x| x.id == id) { v.remove(i); } }); }>"删除"</button></td>
                        </tr>
                    </For>
                </tbody>
            </table>
            <div class="mt8"><button class="btn sm" on:click=move |_| rows.update(|v| v.push(blank_row()))>"＋ 新增一行"</button></div>
            {move || err.get().map(|e| view! { <div class="err mt8">{e}</div> })}
        </Dialog>
    }
}

static ROW_ID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);
fn next_id() -> u32 {
    ROW_ID.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
}

fn blank_row() -> RowIn {
    RowIn { id: next_id(), name: RwSignal::new(String::new()), address: RwSignal::new(String::new()), ty: RwSignal::new("u16".into()), rw: RwSignal::new("r".into()), scale: RwSignal::new("1".into()), unit: RwSignal::new(String::new()) }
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
