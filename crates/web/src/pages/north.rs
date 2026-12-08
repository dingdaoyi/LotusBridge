//! 北向应用（sink）与插件（市场 + 已安装）。
use crate::model::*;
use crate::ui::*;
use crate::api::Api;
use leptos::prelude::*;
use wasm_bindgen_futures::spawn_local;
use leptos_router::{components::*, hooks::*, path, NavigateOptions};
use serde_json::{json, Value as Json};
use std::sync::Arc;

// ═══════════ 北向应用 ═══════════

#[component]
pub fn Sinks() -> impl IntoView {
    let sinks = LocalResource::new(|| Api::get::<Vec<Sink>>("/sinks"));
    let groups = LocalResource::new(|| Api::get::<Vec<Group>>("/groups"));
    let kinds = LocalResource::new(|| Api::get::<Vec<SinkKind>>("/sink-kinds"));
    let plugins = LocalResource::new(|| async move { Api::get::<Vec<Plugin>>("/plugins").await.map(|p| p.into_iter().filter(|p| p.kind == "sink").collect()) });
    let show_form = RwSignal::new(false);
    let editing = RwSignal::new(None::<Sink>);
    view! {
        <div class="page">
            <div class="toolbar">
                <div class="spacer" />
                <button class="btn primary" on:click=move |_| { editing.set(None); show_form.set(true); }>"＋ 新增"</button>
            </div>
            <div class="cards">
                <For each=move || sinks.get().and_then(|r| r.ok()).unwrap_or_default() key=|s| s.id let:s>
                    <SinkCard s sinks groups editing show_form />
                </For>
            </div>
            <Show when=move || sinks.get().and_then(|r| r.ok()).map_or(false, |v| v.is_empty())>
                <div class="empty">"还没有北向应用。新增一个，把分组数据推到 MQTT / 消智云 / HTTP。"</div>
            </Show>
            <SinkForm open=show_form editing sinks groups kinds plugins />
        </div>
    }
}

#[component]
fn SinkCard(s: Sink, sinks: LocalResource<Result<Vec<Sink>, crate::api::ApiErr>>, groups: LocalResource<Result<Vec<Group>, crate::api::ApiErr>>, editing: RwSignal<Option<Sink>>, show_form: RwSignal<bool>) -> impl IntoView {
    let s = RwSignal::new(s);
    let bound = Memo::new(move |_| groups.get().and_then(|r| r.ok()).unwrap_or_default().into_iter().filter(|g| s.get().group_ids.contains(&g.id)).map(|g| g.name).collect::<Vec<_>>());
    let kind_label = Memo::new(move |_| match s.get().kind.as_str() { "mqtt" => "MQTT", "xiaozhiyun" => "消智云", "http" => "HTTP", "plugin" => "脚本插件", other => other }.to_string());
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
        if !confirm_msg("删除北向应用", &s.name, "？") {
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
        <div class=move || if s.get().enabled { "card" } else { "card off" }>
            <div class="top">
                <span class=move || if s.get().enabled { "tag ok" } else { "tag err" }>
                    <span class=move || if s.get().enabled { "dot on" } else { "dot off" } />{move || if s.get().enabled { "正常" } else { "禁用" }}
                </span>
                <div style="text-align:right"><div class="name">{move || s.get().name}</div><div class="sub">"类型："{kind_label}</div></div>
            </div>
            <div class="body">
                <div class="art"><DeviceArt online=move || s.get().enabled danger=move || !s.get().enabled /></div>
                <div class="stat"><div class="n">{move || s.get().group_ids.len()}</div><div class="l">"绑定分组"</div></div>
            </div>
            <div class="fields"><span>"组"</span><b>{move || bound.get().join(" / ")}</b></div>
            <div class="actions">
                <button on:click=toggle>{move || if s.get().enabled { "禁用" } else { "启用" }}</button>
                <button on:click=move |_| { editing.set(Some(s.get())); show_form.set(true); }>"编辑"</button>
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
        <div class="card">
            <div class="top"><span class="tag">{move || if p.get().builtin { "内置" } else { "插件" }}</span><div style="text-align:right"><div class="name">{move || p.get().label}</div><div class="sub mono">{move || p.get().name}</div></div></div>
            <div class="body"><div class="art"><DeviceArt online=true danger=false /></div><div class="stat"><div class="n">{move || p.get().point_columns.len()}</div><div class="l">"表格列"</div></div></div>
            <div class="fields">
                <span>"模式"</span><b>{move || match p.get().kind.as_str() { "poll" => "轮询", "push" => "推送", _ => "轮询+推送" }.to_string()}</b>
                <span>"配置项"</span><b>{move || p.get().device_schema.get("properties").and_then(Json::as_object).map(|m| m.len()).unwrap_or(0)}</b>
            </div>
            <div class="actions">
                <a class="btn link" href="/devices" style="flex:1;display:flex;align-items:center;justify-content:center">"去使用"</a>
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
    let del = move |_| {
        let p = p.get();
        if confirm_msg("删除插件", &p.name, "？使用它的设备将无法连接。") {
            spawn_local(async move { match Api::delete::<Json>(&format!("/plugins/{}", p.id)).await { Ok(_) => { plugins.refetch(); protocols.refetch(); } Err(e) => toast("err", &e.msg) } })
        }
    };
    view! {
        <div class=move || if p.get().registered { "card" } else { "card off" }>
            <div class="top"><span class=move || if p.get().registered { "tag ok" } else { "tag err" }>{move || if p.get().registered { "已注册" } else { "启动失败" }}</span><div style="text-align:right"><div class="name">{move || p.get().name}</div><div class="sub mono">{move || p.get().manifest.get("version").and_then(Json::as_str).unwrap_or("0").to_string()}</div></div></div>
            <div class="fields" style="grid-template-columns:1fr 1fr">
                <span>"类型"</span><b>{move || if p.get().kind == "protocol" { "协议" } else { "北向" }}</b>
                <span>"标签"</span><b>{move || p.get().manifest.get("label").and_then(Json::as_str).unwrap_or("").to_string()}</b>
                <span>"命令"</span><b class="mono">{move || p.get().command}</b>
            </div>
            <div class="actions">
                <button on:click=toggle>{move || if p.get().enabled { "停用" } else { "启用" }}</button>
                <button on:click=test>"测试"</button>
                <button class="danger" on:click=del>"删除"</button>
            </div>
        </div>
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
                    kind.set(String::new());
                    config.set(json!({}));
                    enabled.set(true);
                    bound.set(Vec::new());
                }
            }
            err.set(None);
        }
    });
    Effect::new(move |_| {
        let _ = kind.get();
        if open.get() && editing.with(|e| e.as_ref().map_or(true, |s| s.kind != kind.get())) {
            config.set(json!({}));
        }
    });
    let schema = Memo::new(move |_| {
        let k = kind.get();
        if k == "plugin" {
            return json!({"type":"object","required":["pluginId"],"properties":{"pluginId":{"type":"integer","title":"插件","ui:widget":"plugin"}}});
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
        <Dialog open title=move || editing.with(|e| e.is_some()).then_some("编辑北向应用").unwrap_or("新增北向应用").to_string()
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
                            <select class="select" prop:value=move || kind.get() on:change=move |e| kind.set(event_target_value(&e))>
                                <option value="">"请选择"</option>
                                <For each=move || kinds.get().and_then(|r| r.ok()).unwrap_or_default() key=|k| k.kind.clone() let:k>
                                    <option value=k.kind.clone()>{k.label}</option>
                                </For>
                                <option value="plugin">"已安装的北向插件"</option>
                            </select>
                        </Field>
                    </div>
                    <Show when=move || kind.get() == "plugin" fallback=move || view! { <SchemaForm schema=move || schema.get() value=config /> }>
                        <div class="form-grid">
                            <Field label="插件" required=true>
                                <select class="select" on:change=move |e| {
                                    let v = event_target_value(&e);
                                    config.update(|c| c["pluginId"] = v.parse::<i64>().map(|n| json!(n)).unwrap_or(Json::Null));
                                }>
                                    <option value="">"请选择"</option>
                                    <For each=move || plugins.get().and_then(|r| r.ok()).unwrap_or_default() key=|p| p.id let:p>
                                        <option value=p.id.to_string()>{p.name}</option>
                                    </For>
                                </select>
                            </Field>
                        </div>
                    </Show>
                    <div class="mt8"><label class="radio-row"><input type="checkbox" prop:checked=move || enabled.get() on:change=move |e| enabled.set(event_target_checked(&e)) />"启用"</label></div>
                    {move || err.get().map(|e| view! { <div class="err mt8">{e}</div> })}
                </div>
                <div class="doc">
                    <h4>"绑定分组"</h4>
                    <div class="muted" style="font-size:12px;margin-bottom:8px">"勾选哪些分组的数据推送到这个应用"</div>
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

#[component]
pub fn Plugins() -> impl IntoView {
    let loc = use_location();
    let tab = Memo::new(move |_| if loc.search.with(|q| q.to_string()).contains("tab=market") { "market" } else { "installed" });
    let navigate = use_navigate();
    let navigate2 = navigate.clone();
    view! {
        <div class="page">
            <div class="tabs">
                <button class=move || (tab.get() == "market").then_some("active").unwrap_or("") on:click=move |_| navigate("/plugins?tab=market", NavigateOptions::default())>"插件市场"</button>
                <button class=move || (tab.get() == "installed").then_some("active").unwrap_or("") on:click=move |_| navigate2("/plugins", NavigateOptions::default())>"已安装"</button>
            </div>
            <Show when=move || tab.get() == "market" fallback=|| view! { <InstalledPlugins /> }>
                <PluginMarket />
            </Show>
        </div>
    }
}

/// 市场：内置协议卡片 + 「安装」一个脚本插件（填命令或上传 .py）。
#[component]
fn PluginMarket() -> impl IntoView {
    let protocols = LocalResource::new(|| Api::get::<Vec<ProtocolMeta>>("/protocols"));
    let plugins = LocalResource::new(|| Api::get::<Vec<Plugin>>("/plugins"));
    let show = RwSignal::new(false);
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
                    show.set(false);
                    name.set(String::new());
                    command.set(String::new());
                    file_name.set(String::new());
                    file_content.set(String::new());
                    plugins.refetch();
                    protocols.refetch();
                }
                Err(e) => err.set(Some(e.msg)),
            }
        });
    };
    view! {
        <div class="toolbar">
            <span class="muted">"内置协议开箱即用；脚本插件用 Python/shell 写，一行一个 JSON，见 plugins/lotus_plugin.py"</span>
            <div class="spacer" />
            <button class="btn primary" on:click=move |_| { err.set(None); show.set(true); }>"⤒ 安装插件"</button>
        </div>
        <div class="cards">
            <For each=move || protocols.get().and_then(|r| r.ok()).unwrap_or_default() key=|p| p.name.clone() let:p>
                <ProtocolCard p />
            </For>
            <For each=move || plugins.get().and_then(|r| r.ok()).unwrap_or_default().into_iter().filter(|p| p.kind == "protocol") key=|p| p.id let:p>
                <PluginCard p plugins protocols />
            </For>
        </div>
        <Dialog open=show title="安装插件".to_string() size="sm" footer=Arc::new(move || view! {
            <button class="btn primary" on:click=install>"安装"</button>
            <button class="btn" on:click=move |_| show.set(false)>"取消"</button>
        }.into_any())>
            <div class="form-grid">
                <Field label="插件名" required=true help="字母数字 - _，安装后作为协议名"><TextInput value=name placeholder="如 my-driver" /></Field>
                <Field label="类型" required=true>
                    <select class="select" prop:value=move || kind.get() on:change=move |e| kind.set(event_target_value(&e))>
                        <option value="protocol">"协议（南向）"</option><option value="sink">"北向应用"</option>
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
            {move || err.get().map(|e| view! { <div class="err mt8">{e}</div> })}
        </Dialog>
    }
}

#[component]
fn InstalledPlugins() -> impl IntoView {
    let plugins = LocalResource::new(|| Api::get::<Vec<Plugin>>("/plugins"));
    let protocols = LocalResource::new(|| Api::get::<Vec<ProtocolMeta>>("/protocols"));
    view! {
        <>
            <div class="toolbar">
                <span class="muted">"内置协议不可删除；脚本插件可停用 / 测试 / 删除"</span>
                <div class="spacer" />
                <a class="btn primary" href="/plugins?tab=market">"⤒ 安装插件"</a>
            </div>
            <div class="cards">
                <For each=move || protocols.get().and_then(|r| r.ok()).unwrap_or_default() key=|p| p.name.clone() let:p>
                    <ProtocolCard p />
                </For>
                <For each=move || plugins.get().and_then(|r| r.ok()).unwrap_or_default() key=|p| p.id let:p>
                    <PluginCard p plugins protocols />
                </For>
            </div>
        </>
    }
}
