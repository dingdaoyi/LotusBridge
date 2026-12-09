//! 转发应用（sink）与插件（已安装 = 内置 + 插件；插件中心；手动导入）。
use crate::model::*;
use crate::ui::*;
use crate::api::Api;
use leptos::prelude::*;
use wasm_bindgen_futures::spawn_local;
use leptos_router::{components::*, hooks::*, path, NavigateOptions};
use serde_json::{json, Value as Json};
use std::sync::Arc;

// ═══════════ 转发应用 ═══════════

#[component]
pub fn Sinks() -> impl IntoView {
    let sinks = LocalResource::new(|| Api::get::<Vec<Sink>>("/sinks"));
    let groups = LocalResource::new(|| Api::get::<Vec<Group>>("/groups"));
    let kinds = LocalResource::new(|| Api::get::<Vec<SinkKind>>("/sink-kinds"));
    let plugins = LocalResource::new(|| async move { Api::get::<Vec<Plugin>>("/plugins").await.map(|p| p.into_iter().filter(|p| p.kind == "sink").collect()) });
    let show_form = RwSignal::new(false);
    let editing = RwSignal::new(None::<Sink>);
    let q = RwSignal::new(String::new());
    let fkind = RwSignal::new(String::new());
    let list = Memo::new(move |_| {
        let (q, fk) = (q.get().trim().to_string(), fkind.get());
        sinks.get().and_then(|r| r.ok()).unwrap_or_default().into_iter()
            .filter(|s| (q.is_empty() || s.name.contains(&q)) && (fk.is_empty() || s.kind == fk)).collect::<Vec<_>>()
    });
    view! {
        <div class="page">
            <div class="toolbar">
                <select class="select w220" on:change=move |e| fkind.set(event_target_value(&e))>
                    <option value="">"选择应用类型"</option>
                    <For each=move || kinds.get().and_then(|r| r.ok()).unwrap_or_default() key=|k| k.kind.clone() let:k>
                        <option value=k.kind.clone()>{k.label}</option>
                    </For>
                </select>
                <TextInput value=q placeholder="应用名称" />
                <button class="btn primary" on:click=move |_| sinks.refetch()>"🔍 查询"</button>
                <button class="btn primary" on:click=move |_| { editing.set(None); show_form.set(true); }>"＋ 新增"</button>
            </div>
            <div class="cards">
                <For each=move || list.get() key=|s| row_key(s.id, s) let:s>
                    <SinkCard s sinks groups plugins editing show_form />
                </For>
            </div>
            <Show when=move || sinks.get().and_then(|r| r.ok()).map_or(false, |v| v.is_empty())>
                <div class="empty">"还没有转发应用。新增一个，把采集组数据推到 MQTT / 消智云 / HTTP。"</div>
            </Show>
            <div class="pager"><span>{move || format!("共 {} 条", list.get().len())}</span></div>
            <SinkForm open=show_form editing sinks groups kinds plugins />
        </div>
    }
}

#[component]
fn SinkCard(s: Sink, sinks: LocalResource<Result<Vec<Sink>, crate::api::ApiErr>>, groups: LocalResource<Result<Vec<Group>, crate::api::ApiErr>>, plugins: LocalResource<Result<Vec<Plugin>, crate::api::ApiErr>>, editing: RwSignal<Option<Sink>>, show_form: RwSignal<bool>) -> impl IntoView {
    let s = RwSignal::new(s);
    let bound = Memo::new(move |_| groups.get().and_then(|r| r.ok()).unwrap_or_default().into_iter().filter(|g| s.get().group_ids.contains(&g.id)).map(|g| g.name).collect::<Vec<_>>());
    let kind_label = Memo::new(move |_| {
        let k = s.get().kind;
        if k == "plugin" {
            let id = s.with(|s| s.config["pluginId"].as_i64());
            return plugins.get().and_then(|r| r.ok()).and_then(|l| l.into_iter().find(|p| Some(p.id) == id)).map(|p| format!("插件 · {}", p.name)).unwrap_or_else(|| "插件".into());
        }
        match k.as_str() { "mqtt" => "MQTT", "xiaozhiyun" => "消智云", "http" => "HTTP", other => other }.to_string()
    });
    let toggle = move |_| {
        let s = s.get();
        spawn_local(async move {
            let body = json!({"name": s.name, "kind": s.kind, "config": s.config, "enabled": !s.enabled, "groupIds": s.group_ids});
            match Api::put_json::<Sink>(&format!("/sinks/{}", s.id), body).await {
                Ok(_) => sinks.refetch(),
                Err(e) => toast("err", &e.msg),
            }
        })
    };
    let del = move |_| {
        let s = s.get();
        if !confirm_msg("删除转发应用", &s.name, "？") {
            return;
        }
        spawn_local(async move {
            match Api::delete::<Json>(&format!("/sinks/{}", s.id)).await {
                Ok(_) => {
                    toast("ok", "已删除");
                    sinks.refetch()
                }
                Err(e) => toast("err", &e.msg),
            }
        })
    };
    view! {
        <div class=move || format!("card dev {}", if s.get().enabled { "on" } else { "off" })>
            <div class="art-col">
                <span class="st">{move || if s.get().enabled { "正常" } else { "禁用" }}</span>
                <img class="art" src=move || if s.get().enabled { "/art/device-online.png" } else { "/art/device-offline.png" } alt="" />
            </div>
            <div class="info">
                <div class="name">{move || s.get().name}</div>
                <div class="kv">
                    <span>"采集组："</span><b>{move || bound.get().join(" / ")}</b>
                    <span>"类型："</span><b>{kind_label}</b>
                </div>
                <div class="stats">
                    <div class="stat"><div class="n">{move || s.get().group_ids.len()}</div><div class="l">"采集组数"</div></div>
                </div>
            </div>
            <div class="actions">
                <button on:click=toggle>{move || if s.get().enabled { "禁用" } else { "启用" }}</button><i />
                <button on:click=move |_| { editing.set(Some(s.get())); show_form.set(true); }>"编辑"</button><i />
                <button class="danger" on:click=del>"删除"</button>
            </div>
        </div>
    }
}

/// 一张协议卡（内置或插件协议）。
#[component]
fn ProtocolCard(p: ProtocolMeta) -> impl IntoView {
    let p = RwSignal::new(p);
    view! {
        <div class="card dev plug">
            <div class="art-col">
                <span class="st">{move || if p.get().builtin { "内置" } else { "插件" }}</span>
                <img class="art" src="/art/device-online.png" alt="" />
            </div>
            <div class="info">
                <div class="name">{move || p.get().label}</div>
                <div class="kv">
                    <span>"标识："</span><b class="mono">{move || p.get().name}</b>
                    <span>"模式："</span><b>{move || match p.get().kind.as_str() { "poll" => "轮询", "push" => "推送", _ => "轮询+推送" }.to_string()}</b>
                    <span>"配置项："</span><b>{move || p.get().device_schema.get("properties").and_then(Json::as_object).map(|m| m.len()).unwrap_or(0)}</b>
                </div>
            </div>
            <div class="actions">
                <a href="/devices">"去使用"</a>
            </div>
        </div>
    }
}

/// 一张已安装插件卡。
#[component]
fn PluginCard(p: Plugin, plugins: LocalResource<Result<Vec<Plugin>, crate::api::ApiErr>>, protocols: LocalResource<Result<Vec<ProtocolMeta>, crate::api::ApiErr>>) -> impl IntoView {
    let p = RwSignal::new(p);
    let toggle = move |_| {
        let p = p.get();
        spawn_local(async move {
            match Api::put_json::<Plugin>(&format!("/plugins/{}", p.id), json!({"enabled": !p.enabled})).await {
                Ok(_) => { plugins.refetch(); protocols.refetch(); }
                Err(e) => toast("err", &e.msg),
            }
        })
    };
    let test = move |_| {
        let p = p.get();
        spawn_local(async move {
            match Api::post_json::<Json>(&format!("/plugins/{}/test", p.id), json!({})).await {
                Ok(_) => { toast("ok", "describe 成功"); plugins.refetch(); }
                Err(e) => toast("err", &format!("测试失败: {}", e.msg)),
            }
        })
    };
    let show_logs = RwSignal::new(false);
    let del = move |_| {
        let p = p.get();
        if confirm_msg("删除插件", &p.name, "？使用它的设备将无法连接。") {
            spawn_local(async move { match Api::delete::<Json>(&format!("/plugins/{}", p.id)).await { Ok(_) => { plugins.refetch(); protocols.refetch(); } Err(e) => toast("err", &e.msg) } })
        }
    };
    view! {
        <div class="card dev plug">
            <div class="art-col">
                <span class="st plugin">{move || if p.get().kind == "protocol" { "插件" } else { "转发插件" }}</span>
                <img class="art" src=move || if p.get().registered { "/art/device-online.png" } else { "/art/device-error.png" } alt="" />
            </div>
            <div class="info">
                <div class="name">{move || p.get().name}</div>
                <div class="kv">
                    <span>"版本："</span><b>{move || p.get().manifest.get("version").and_then(Json::as_str).unwrap_or("0").to_string()}</b>
                    <span>"状态："</span><b>{move || match (p.get().registered, p.get().enabled) { (true, true) => "已注册 · 启用", (true, false) => "已注册 · 停用", _ => "启动失败" }.to_string()}</b>
                    <span>"命令："</span><b class="mono">{move || p.get().command}</b>
                </div>
            </div>
            <div class="actions">
                <button on:click=toggle>{move || if p.get().enabled { "停用" } else { "启用" }}</button><i />
                <button on:click=test>"测试"</button><i />
                <button on:click=move |_| show_logs.set(true)>"日志"</button><i />
                <button class="danger" on:click=del>"删除"</button>
            </div>
        </div>
        <PluginLogDialog name=p.with(|p| p.name.clone()) show=show_logs />
    }
}

#[derive(serde::Deserialize, Clone)]
struct PlugLogLine {
    ts: String,
    line: String,
}

/// The plugin's stderr, tailed live: what `self.log(...)` in the plugin script wrote.
#[component]
fn PluginLogDialog(#[prop(into)] name: String, show: RwSignal<bool>) -> impl IntoView {
    let tick = RwSignal::new(0u32);
    let n = name.clone();
    let lines = LocalResource::new(move || {
        let _ = tick.get();
        let n = n.clone();
        async move {
            Api::get::<Json>(&format!("/plugins/{n}/logs?limit=300")).await.ok()
                .and_then(|j| serde_json::from_value::<Vec<PlugLogLine>>(j["lines"].clone()).ok())
                .unwrap_or_default()
        }
    });
    let n = name.clone();
    spawn_local(async move {
        loop {
            gloo_timers::future::TimeoutFuture::new(3000).await;
            if !show.try_get().unwrap_or(false) {
                continue;
            }
            tick.try_update(|t| *t += 1);
        }
    });
    let name2 = name.clone();
    let title = Memo::new(move |_| format!("插件日志 · {name}"));
    // follow the newest line, unless the user scrolled up to read
    let stick = RwSignal::new(true);
    let box_ref: NodeRef<leptos::html::Div> = NodeRef::new();
    Effect::new(move |_| {
        lines.get();
        if stick.get() {
            if let Some(el) = box_ref.get() {
                el.set_scroll_top(el.scroll_height());
            }
        }
    });
    view! {
        <Dialog open=show title=title footer=Arc::new(move || {
            let n = name2.clone();
            let clear = move |_| {
                let n = n.clone();
                spawn_local(async move {
                    if Api::delete::<Json>(&format!("/plugins/{n}/logs")).await.is_ok() {
                        tick.try_update(|t| *t += 1);
                    }
                })
            };
            view! {
                <button class="btn" on:click=clear>"清空"</button>
                <button class="btn primary" on:click=move |_| show.set(false)>"关闭"</button>
            }.into_any()
        })>
            <div class="plug-log mono" node_ref=box_ref on:scroll=move |_| {
                if let Some(el) = box_ref.get() {
                    stick.set(el.scroll_top() + el.client_height() >= el.scroll_height() - 24);
                }
            }>
                {move || match lines.get().unwrap_or_default() {
                    l if !l.is_empty() => view! {
                        <For each=move || lines.get().unwrap_or_default() key=|l| format!("{}|{}", l.ts, l.line) let:l>
                            <div><span class="t">{l.ts.get(11..19).unwrap_or("").to_string()}</span>{l.line}</div>
                        </For>
                    }.into_any(),
                    _ => view! { <p class="muted">"还没有日志。插件里用 self.log(…) 或 print(…, file=sys.stderr) 写的内容会显示在这里，每 3 秒刷新。"</p> }.into_any(),
                }}
            </div>
        </Dialog>
    }
}

#[component]
fn SinkForm(open: RwSignal<bool>, editing: RwSignal<Option<Sink>>, sinks: LocalResource<Result<Vec<Sink>, crate::api::ApiErr>>, groups: LocalResource<Result<Vec<Group>, crate::api::ApiErr>>, kinds: LocalResource<Result<Vec<SinkKind>, crate::api::ApiErr>>, plugins: LocalResource<Result<Vec<Plugin>, crate::api::ApiErr>>) -> impl IntoView {
    let name = RwSignal::new(String::new());
    let kind = RwSignal::new(String::new());
    let config = RwSignal::new(json!({}));
    let enabled = RwSignal::new(true);
    let bound = RwSignal::new(Vec::<i64>::new());
    let err = RwSignal::new(None::<String>);
    Effect::new(move |_| {
        if open.get() {
            match editing.get() {
                Some(s) => {
                    name.set(s.name.clone());
                    kind.set(s.kind.clone());
                    config.set(s.config.clone());
                    enabled.set(s.enabled);
                    bound.set(s.group_ids.clone());
                }
                None => {
                    name.set(String::new());
                    kind.set("http".into());
                    config.set(json!({}));
                    enabled.set(true);
                    bound.set(Vec::new());
                }
            }
            err.set(None);
        }
    });
    Effect::new(move |_| {
        let k = kind.get();
        // the type dropdown sets `pluginId` together with the kind; don't wipe it right after
        let picked_plugin = k == "plugin" && config.with(|c| c.get("pluginId").is_some());
        if !picked_plugin && open.get() && editing.with(|e| e.as_ref().map_or(true, |s| s.kind != k)) {
            config.set(json!({}));
        }
    });
    let schema = Memo::new(move |_| {
        let k = kind.get();
        if k == "plugin" {
            // the plugin's own parameters (credentials, urls, …) are whatever it declares as deviceSchema
            let pid = config.with(|c| c["pluginId"].as_i64());
            return plugins.get().and_then(|r| r.ok()).and_then(|l| l.into_iter().find(|p| Some(p.id) == pid)).and_then(|p| p.manifest.get("deviceSchema").cloned()).unwrap_or(json!({}));
        }
        kinds.get().and_then(|r| r.ok()).and_then(|l| l.into_iter().find(|x| x.kind == k)).map(|x| x.schema).unwrap_or(json!({}))
    });
    let doc = Memo::new(move |_| kinds.get().and_then(|r| r.ok()).and_then(|l| l.into_iter().find(|x| x.kind == kind.get())).and_then(|x| x.doc).unwrap_or_default());
    let toggle_bound = move |id: i64, on: bool| bound.update(|v| {
        v.retain(|x| *x != id);
        if on {
            v.push(id);
        }
    });
    let save = move |_| {
        if name.get().trim().is_empty() || kind.get().is_empty() {
            err.set(Some("请填写名称并选择类型".into()));
            return;
        }
        let (name, kind, config, enabled, bound, id) = (name.get().trim().to_string(), kind.get(), config.get(), enabled.get(), bound.get(), editing.with(|e| e.as_ref().map(|s| s.id)));
        spawn_local(async move {
            let body = json!({"name": name, "kind": kind, "config": config, "enabled": enabled, "groupIds": bound});
            let r = match id {
                Some(id) => Api::put_json::<Sink>(&format!("/sinks/{id}"), body).await.map(|_| ()),
                None => Api::post_json::<Sink>("/sinks", body).await.map(|_| ()),
            };
            match r {
                Ok(()) => {
                    toast("ok", "已保存");
                    open.set(false);
                    sinks.refetch();
                }
                Err(e) => err.set(Some(e.msg)),
            }
        });
    };
    let test = move |_| {
        let (kind, config) = (kind.get(), config.get());
        spawn_local(async move {
            match Api::post_json::<Json>("/sinks/test", json!({"kind": kind, "config": config})).await {
                Ok(_) => toast("ok", "连接成功"),
                Err(e) => toast("err", &e.msg),
            }
        });
    };
    view! {
        <Dialog open title=move || editing.with(|e| e.is_some()).then_some("编辑转发应用").unwrap_or("新增转发应用").to_string()
            footer=Arc::new(move || view! {
                <button class="btn" on:click=test>"测试连接"</button>
                <button class="btn primary" on:click=save>"保存"</button>
                <button class="btn" on:click=move |_| open.set(false)>"取消"</button>
            }.into_any())>
            <div class="cols">
                <div>
                    <div class="form-grid">
                        <Field label="名称" required=true><TextInput value=name placeholder="如 推送到云平台" /></Field>
                        <Field label="类型" required=true>
                            <select class="select" prop:value=move || match kind.get().as_str() { "plugin" => format!("plugin:{}", config.get()["pluginId"]), k => k.to_string() } on:change=move |e| {
                                let v = event_target_value(&e);
                                match v.strip_prefix("plugin:") {
                                    Some(id) => { kind.set("plugin".into()); config.set(json!({ "pluginId": id.parse::<i64>().unwrap_or(0) })); }
                                    None => kind.set(v),
                                }
                            }>
                                <option value="http">"HTTP"</option>
                                <option value="mqtt">"MQTT"</option>
                                <optgroup label="插件">
                                    <For each=move || plugins.get().and_then(|r| r.ok()).unwrap_or_default() key=|p| p.id let:p>
                                        <option value=format!("plugin:{}", p.id)>{move || format!("{} {}", p.name, p.manifest.get("label").and_then(Json::as_str).unwrap_or(""))}</option>
                                    </For>
                                    <Show when=move || plugins.get().and_then(|r| r.ok()).map(|l| l.is_empty()).unwrap_or(true)>
                                        <option disabled=true value="">"暂无转发插件，去「插件中心」安装"</option>
                                    </Show>
                                </optgroup>
                                <option value="exec">"脚本命令…"</option>
                            </select>
                        </Field>
                    </div>
                    <Show when=move || kind.get() == "plugin" && schema.with(|s| s.get("properties").and_then(Json::as_object).is_some_and(|p| !p.is_empty()))>
                        <div class="muted" style="margin-top:10px">"插件参数（保存后作为启动参数传给插件）"</div>
                    </Show>
                    <SchemaForm schema=move || schema.get() value=config />
                    <div class="mt8"><label class="radio-row"><input type="checkbox" prop:checked=move || enabled.get() on:change=move |e| enabled.set(event_target_checked(&e)) />"启用"</label></div>
                    {move || err.get().map(|e| view! { <div class="err mt8">{e}</div> })}
                </div>
                <div class="doc">
                    <h4>"绑定采集组"</h4>
                    <div class="muted" style="font-size:12px;margin-bottom:8px">"勾选哪些采集组的数据推送到这个应用"</div>
                    <For each=move || groups.get().and_then(|r| r.ok()).unwrap_or_default() key=|g| g.id let:g>
                        <label class="radio-row" style="height:28px">
                            <input type="checkbox" prop:checked=move || bound.with(|v| v.contains(&g.id))
                                on:change=move |e| { let on = event_target_checked(&e); bound.update(|v| { v.retain(|x| *x != g.id); if on { v.push(g.id); } }); } />
                            {g.name}
                        </label>
                    </For>
                    <DocPanel doc=move || doc.get() />
                </div>
            </div>
        </Dialog>
    }
}

// ═══════════ 插件 ═══════════

/// Current tab of the plugin page, shared so other tabs (e.g. 「上传插件」) can switch it.
static PLUGIN_TAB: std::sync::OnceLock<RwSignal<String>> = std::sync::OnceLock::new();

#[component]
pub fn Plugins() -> impl IntoView {
    let tab = *PLUGIN_TAB.get_or_init(|| crate::ui::global(|| RwSignal::new("installed".to_string())));
    let protocols = LocalResource::new(|| Api::get::<Vec<ProtocolMeta>>("/protocols"));
    let plugins = LocalResource::new(|| Api::get::<Vec<Plugin>>("/plugins"));
    let center = LocalResource::new(|| Api::get::<Vec<CenterPlugin>>("/plugin-center"));
    let tabs = [("installed", "已安装"), ("center", "插件中心"), ("import", "手动导入")];
    view! {
        <div class="page">
            <div class="tabs">
                <For each=move || tabs.to_vec() key=|t| t.0 let:t>
                    <button class=move || (tab.get() == t.0).then_some("active").unwrap_or("") on:click=move |_| tab.set(t.0.to_string())>{t.1}</button>
                </For>
            </div>
            <Show when=move || tab.get() == "center"><CenterList center plugins protocols /></Show>
            <Show when=move || tab.get() == "import"><ImportForm plugins protocols /></Show>
            <Show when=move || tab.get() == "installed"><InstalledList plugins protocols /></Show>
        </div>
    }
}

#[component]
fn CenterList(center: LocalResource<Result<Vec<CenterPlugin>, crate::api::ApiErr>>, plugins: LocalResource<Result<Vec<Plugin>, crate::api::ApiErr>>, protocols: LocalResource<Result<Vec<ProtocolMeta>, crate::api::ApiErr>>) -> impl IntoView {
    let kind = RwSignal::new(String::new());
    let q = RwSignal::new(String::new());
    let list = Memo::new(move |_| {
        let (k, q) = (kind.get(), q.get().trim().to_string());
        center.get().and_then(|r| r.ok()).unwrap_or_default().into_iter()
            .filter(|p| (k.is_empty() || p.kind == k) && (q.is_empty() || p.label.contains(&q) || p.name.contains(&q))).collect::<Vec<_>>()
    });
    let filters = [("", "全部"), ("protocol", "协议"), ("sink", "转发")];
    view! {
        <>
            <div class="toolbar">
                <div class="tabs inline">
                    <For each=move || filters.to_vec() key=|f| f.0 let:f>
                        <button class=move || (kind.get() == f.0).then_some("active").unwrap_or("") on:click=move |_| kind.set(f.0.to_string())>{f.1}</button>
                    </For>
                </div>
                <button class="btn primary" on:click=move |_| { let t = *PLUGIN_TAB.get().expect("tab"); t.set("import".into()); }>"⤒ 手动导入"</button>
            </div>
            <div class="toolbar">
                <TextInput value=q placeholder="搜索插件" />
                <button class="btn primary" on:click=move |_| center.refetch()>"🔍 查询"</button>
            </div>
            {move || center.get().and_then(|r| r.err()).map(|e| view! { <div class="empty">{format!("插件中心不可用：{}", e.msg)}</div> })}
            <div class="cards">
                <For each=move || list.get() key=|p| p.name.clone() let:p>
                    <CenterRow p center plugins protocols />
                </For>
            </div>
        </>
    }
}

#[component]
fn CenterRow(p: CenterPlugin, center: LocalResource<Result<Vec<CenterPlugin>, crate::api::ApiErr>>, plugins: LocalResource<Result<Vec<Plugin>, crate::api::ApiErr>>, protocols: LocalResource<Result<Vec<ProtocolMeta>, crate::api::ApiErr>>) -> impl IntoView {
    let p = RwSignal::new(p);
    let busy = RwSignal::new(false);
    let detail = RwSignal::new(false);
    let install = move |_| {
        busy.set(true);
        let name = p.with(|p| p.name.clone());
        spawn_local(async move {
            match Api::post_json::<Json>("/plugin-center/install", json!({ "name": name })).await {
                Ok(_) => {
                    toast("ok", "安装成功");
                    plugins.refetch();
                    protocols.refetch();
                    center.refetch();
                }
                Err(e) => toast("err", &e.msg),
            }
            busy.set(false);
        })
    };
    view! {
        <div class="card dev plug">
            <div class="art-col">
                <span class="st">{move || if p.with(|p| p.kind == "protocol") { "协议" } else { "应用" }}</span>
                <img class="art" src="/art/device-online.png" alt="" />
            </div>
            <div class="info">
                <div class="name">{move || p.with(|p| p.label.clone())}</div>
                <div class="kv">
                    <span>"版本："</span><b>{move || p.with(|p| p.version.clone())}</b>
                    <span>"名称："</span><b class="mono">{move || p.with(|p| p.name.clone())}</b>
                    <span>"说明："</span><b>{move || p.with(|p| p.description.clone())}</b>
                </div>
            </div>
            <div class="actions">
                <Show when=move || !p.with(|p| p.installed) fallback=|| view! { <button disabled=true>"已安装"</button> }>
                    <button disabled=move || busy.get() on:click=install>"安装"</button>
                </Show><i />
                <button on:click=move |_| detail.update(|d| *d = !*d)>"详情"</button>
            </div>
        </div>
        <Dialog open=detail title=move || p.with(|p| p.label.clone()) size="sm">
            <div class="kv">
                <span class="k">"名称"</span><span class="v mono">{move || p.with(|p| p.name.clone())}</span>
                <span class="k">"类型"</span><span class="v">{move || if p.with(|p| p.kind == "protocol") { "采集协议（采集）" } else { "转发应用（脚本插件）" }}</span>
                <span class="k">"版本"</span><span class="v">{move || p.with(|p| p.version.clone())}</span>
                <span class="k">"入口"</span><span class="v mono">{move || p.with(|p| p.entry.clone())}</span>
            </div>
            <p class="muted mt16">{move || p.with(|p| p.description.clone())}</p>
        </Dialog>
    }
}

#[component]
fn ImportForm(plugins: LocalResource<Result<Vec<Plugin>, crate::api::ApiErr>>, protocols: LocalResource<Result<Vec<ProtocolMeta>, crate::api::ApiErr>>) -> impl IntoView {
    let name = RwSignal::new(String::new());
    let kind = RwSignal::new("protocol".to_string());
    let command = RwSignal::new(String::new());
    let file_name = RwSignal::new(String::new());
    let file_content = RwSignal::new(String::new());
    let err = RwSignal::new(None::<String>);
    let install = move |_| {
        let n = name.get().trim().to_string();
        let cmd = command.get().trim().to_string();
        let (k, fname, content) = (kind.get(), file_name.get(), file_content.get());
        if n.is_empty() {
            err.set(Some("请填写插件名（字母数字 - _）".into()));
            return;
        }
        if cmd.is_empty() && (fname.is_empty() || content.is_empty()) {
            err.set(Some("填命令，或选择一个脚本文件".into()));
            return;
        }
        spawn_local(async move {
            let r = if cmd.is_empty() {
                Api::post_json::<Json>("/plugins/upload", json!({"name": n, "kind": k, "filename": fname, "content": content})).await
            } else {
                Api::post_json::<Json>("/plugins", json!({"name": n, "kind": k, "command": cmd})).await
            };
            match r {
                Ok(_) => {
                    toast("ok", "安装成功");
                    name.set(String::new());
                    command.set(String::new());
                    file_name.set(String::new());
                    file_content.set(String::new());
                    err.set(None);
                    plugins.refetch();
                    protocols.refetch();
                }
                Err(e) => err.set(Some(e.msg)),
            }
        });
    };
    view! {
        <div class="card" style="max-width:760px;padding:20px">
            <div class="form-grid">
                <Field label="插件名" required=true help="字母数字 - _"><TextInput value=name placeholder="如 my-driver" /></Field>
                <Field label="类型" required=true help="采集协议到「设备接入」选用；转发插件到「数据转发」选用">
                    <select class="select" prop:value=move || kind.get() on:change=move |e| kind.set(event_target_value(&e))>
                        <option value="protocol">"采集协议"</option><option value="sink">"转发插件"</option>
                    </select>
                </Field>
                <div class="span2"><Field label="启动命令" help="留空则改为上传脚本"><TextInput value=command placeholder="python3 plugins/examples/cpu_temp.py" /></Field></div>
                <div class="span2">
                    <div class="field"><label>"或上传脚本"</label>
                        <input type="file" accept=".py,.sh" on:change=move |e| {
                            let input = event_target::<leptos::web_sys::HtmlInputElement>(&e);
                            if let Some(f) = input.files().and_then(|l| l.item(0)) {
                                file_name.set(f.name());
                                read_file_text(f, move |t| file_content.set(t));
                            }
                        } />
                        <span class="help">{move || file_name.get()}</span>
                    </div>
                </div>
            </div>
            <div class="mt16 row">
                <button class="btn primary" on:click=install>"安装"</button>
                <span class="muted">"脚本协议：stdin/stdout 一行一个 JSON，模板见 plugins/lotus_plugin.py"</span>
            </div>
            {move || err.get().map(|e| view! { <div class="err mt8">{e}</div> })}
        </div>
    }
}

#[component]
fn InstalledList(plugins: LocalResource<Result<Vec<Plugin>, crate::api::ApiErr>>, protocols: LocalResource<Result<Vec<ProtocolMeta>, crate::api::ApiErr>>) -> impl IntoView {
    let src = RwSignal::new(String::new());
    let q = RwSignal::new(String::new());
    // one list: built-in protocols first, then installed plugins
    let builtin = Memo::new(move |_| {
        let (s, q) = (src.get(), q.get().trim().to_string());
        protocols.get().and_then(|r| r.ok()).unwrap_or_default().into_iter()
            .filter(|p| p.builtin && s != "plugin" && (q.is_empty() || p.label.contains(&q) || p.name.contains(&q))).collect::<Vec<_>>()
    });
    let installed = Memo::new(move |_| {
        let (s, q) = (src.get(), q.get().trim().to_string());
        plugins.get().and_then(|r| r.ok()).unwrap_or_default().into_iter()
            .filter(|p| s != "builtin" && (q.is_empty() || p.name.contains(&q))).collect::<Vec<_>>()
    });
    view! {
        <>
            <div class="toolbar">
                <select class="select w220" on:change=move |e| src.set(event_target_value(&e))>
                    <option value="">"全部"</option><option value="builtin">"内置"</option><option value="plugin">"插件"</option>
                </select>
                <TextInput value=q placeholder="名称 / 标识" />
                <button class="btn primary" on:click=move |_| { plugins.refetch(); protocols.refetch(); }>"🔍 查询"</button>
                <button class="btn primary" on:click=move |_| { let t = *PLUGIN_TAB.get().expect("tab"); t.set("import".into()); }>"⤒ 手动导入"</button>
            </div>
            <div class="muted" style="margin:-6px 0 8px">"内置协议随网关发布、不可删除；采集插件到「设备接入 → 新增」选用，转发插件到「数据转发 → 新增」选用"</div>
            <div class="cards">
                <For each=move || builtin.get() key=|p| p.name.clone() let:p><ProtocolCard p /></For>
                <For each=move || installed.get() key=|p| row_key(p.id, p) let:p><PluginCard p plugins protocols /></For>
            </div>
        </>
    }
}
