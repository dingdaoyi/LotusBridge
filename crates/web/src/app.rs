use crate::ui::{Dialog, Toasts};
use crate::{api, pages, ws};
use leptos::prelude::*;
use leptos_router::{components::*, hooks::*, path, NavigateOptions};

const NAV: &[(&str, &str, &str)] = &[("/devices", "⌁", "向南链接"), ("/sinks", "⇄", "向北应用"), ("/plugins?tab=market", "⧉", "安装插件"), ("/plugins", "▦", "插件管理"), ("/system", "⚙", "系统管理")];

#[component]
pub fn App() -> impl IntoView {
    view! {
        <>
            <Toasts />
            <Router>
                <Routes fallback=|| view! { <div class="page"><h2>"404"</h2></div> }>
                    <Route path=path!("/login") view=pages::Login />
                    <ParentRoute path=path!("/") view=Layout>
                        <Route path=path!("/") view=pages::Devices />
                        <Route path=path!("/devices") view=pages::Devices />
                        <Route path=path!("/devices/:id/groups") view=pages::Groups />
                        <Route path=path!("/groups/:id/points") view=pages::Points />
                        <Route path=path!("/sinks") view=pages::Sinks />
                        <Route path=path!("/plugins") view=pages::Plugins />
                        <Route path=path!("/alarms") view=pages::Alarms />
                        <Route path=path!("/system") view=pages::System />
                    </ParentRoute>
                </Routes>
            </Router>
        </>
    }
}

fn is_active(path: String, search: String, href: &str) -> bool {
    let (base, query) = href.split_once('?').map_or((href, ""), |(a, b)| (a, b));
    let on_section = path == base || (base != "/" && path.starts_with(&format!("{base}/")));
    if base == "/plugins" {
        let market = search.contains("tab=market");
        return on_section && market == !query.is_empty();
    }
    on_section
}

#[component]
fn Layout() -> impl IntoView {
    Effect::new(move |_| {
        if api::token().get().is_none() {
            let _ = window().location().set_href("/login");
        }
    });
    ws::connect();
    let loc = use_location();
    let path = move || loc.pathname.with(|p| p.to_string());
    let search = move || loc.search.with(|q| q.to_string());
    let badge = Memo::new(move |_| ws::alarms().with(|v| v.len()));
    let navigate = use_navigate();
    // 页头按设计稿 PageHeader 1440×111：第一行居中 logo+标题，右上用户；第二行（y=79）居中分布的 5 个导航 tab
    view! {
        <header class="hdr">
            <div class="glow" />
            <div class="brand"><img src="/art/logo.png" alt="" /><h1>"LotusBridge边缘计算"</h1></div>
            <div class="user">
                <span class="bell" title="消息提醒" on:click=move |_| navigate("/alarms", NavigateOptions::default())>
                    "🔔"
                    <Show when=move || (badge.get() > 0)><span class="badge">{badge}</span></Show>
                </span>
                <img class="avatar" src="/art/logo.png" alt="" />
                <span>"admin"</span>
                <span class="chev">"⌄"</span>
                <button class="linkbtn" on:click=move |_| { api::set_token(None); let _ = window().location().set_href("/login"); }>"退出"</button>
            </div>
            <nav class="nav">
                <For each=move || NAV.to_vec() key=|n| n.0 let:n>
                    <span class=move || is_active(path(), search(), n.0).then_some("active").unwrap_or("")><A href=n.0><i class="ico">{n.1}</i><span>{n.2}</span></A></span>
                </For>
            </nav>
        </header>
        <main><Outlet /></main>
    }
}
