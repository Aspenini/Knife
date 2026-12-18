//! Plugins and mods: what is installed, updates, and installing from Modrinth or Hangar.

use crate::app::{Confirm, State};
use crate::ui::{self, Kind, Ui};
use knife_core::content::{ContentVersion, InstallPlan, InstalledItem, ProjectHit, Provider, SearchSort, UpdateInfo};
use knife_core::instance::Status;
use knife_core::kind::ContentKind;
use knife_core::tasks::TaskState;
use knife_core::{ServerConfig, ServerId};
use rune::file_dialog::FileDialogOptions;
use rune::{col, el, row, El, ScrollSpec, TextEdit};
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum CTab {
    #[default]
    Installed,
    Browse,
}

pub struct Detail {
    pub project: Option<ProjectHit>,
    pub versions: Vec<ContentVersion>,
    pub version_id: String,
    pub loading: bool,
    pub plan: Option<InstallPlan>,
    pub planning: bool,
}

pub struct ContentUi {
    pub id: Option<ServerId>,
    pub tab: CTab,
    pub installed: Vec<InstalledItem>,
    pub loaded: bool,
    pub updates: HashMap<String, UpdateInfo>,
    pub checking: bool,
    pub providers: Vec<Provider>,
    pub provider: Provider,
    pub query: TextEdit,
    pub sort: SearchSort,
    pub hits: Vec<ProjectHit>,
    pub total: u64,
    pub searching: bool,
    seq: u64,
    pub detail: Option<Detail>,
}

impl Default for ContentUi {
    fn default() -> Self {
        ContentUi {
            id: None,
            tab: CTab::Installed,
            installed: Vec::new(),
            loaded: false,
            updates: HashMap::new(),
            checking: false,
            providers: vec![Provider::Modrinth],
            provider: Provider::Modrinth,
            query: TextEdit::new(""),
            sort: SearchSort::Relevance,
            hits: Vec::new(),
            total: 0,
            searching: false,
            seq: 0,
            detail: None,
        }
    }
}

pub fn load(s: &mut State, id: ServerId) {
    let first = s.content_ui.id != Some(id);
    s.content_ui.id = Some(id);
    load_installed(s, id);
    if first {
        s.call(move |k| k.content_providers(id), move |s, p| {
            if s.content_ui.id == Some(id) && !p.is_empty() {
                if !p.contains(&s.content_ui.provider) {
                    s.content_ui.provider = p[0];
                }
                s.content_ui.providers = p;
            }
        });
    }
}

fn load_installed(s: &mut State, id: ServerId) {
    let k = s.knife.clone();
    s.spawn(async move { k.installed_content(id).await }, move |s, list| {
        if s.content_ui.id == Some(id) {
            s.content_ui.installed = list;
            s.content_ui.loaded = true;
        }
    });
}

fn search(s: &mut State, reset: bool) {
    let Some(id) = s.content_ui.id else { return };
    let c = &mut s.content_ui;
    c.seq += 1;
    c.searching = true;
    let (seq, provider, sort, query) = (c.seq, c.provider, c.sort, c.query.text.trim().to_string());
    let offset = if reset { 0 } else { c.hits.len() as u32 };
    let k = s.knife.clone();
    s.spawn_with(async move { k.search_content(id, provider, &query, sort, offset).await }, move |s, r| {
        let c = &mut s.content_ui;
        if c.seq != seq {
            return;
        }
        c.searching = false;
        match r {
            Ok(page) => {
                if reset {
                    c.hits = page.hits;
                } else {
                    c.hits.extend(page.hits);
                }
                c.total = page.total;
            }
            Err(e) => s.fail(&e),
        }
    });
}

fn open_project(s: &mut State, hit: ProjectHit) {
    let Some(id) = s.content_ui.id else { return };
    let project = if hit.provider == Provider::Hangar { hit.slug.clone() } else { hit.id.clone() };
    let provider = hit.provider;
    s.content_ui.detail = Some(Detail { project: Some(hit), versions: Vec::new(), version_id: String::new(), loading: true, plan: None, planning: false });
    let k = s.knife.clone();
    s.spawn_with(async move { k.content_versions(id, provider, &project).await }, |s, r| {
        let Some(d) = s.content_ui.detail.as_mut() else { return };
        d.loading = false;
        match r {
            Ok(v) => {
                d.version_id = v.iter().find(|x| x.channel == "release").or(v.first()).map(|x| x.id.clone()).unwrap_or_default();
                d.versions = v;
            }
            Err(e) => s.fail(&e),
        }
    });
}

fn prepare_install(s: &mut State) {
    let Some(id) = s.content_ui.id else { return };
    let Some(d) = s.content_ui.detail.as_mut() else { return };
    let Some(v) = d.versions.iter().find(|x| x.id == d.version_id).cloned() else { return };
    let (title, icon) = d.project.as_ref().map(|p| (p.title.clone(), p.icon_url.clone())).unwrap_or_default();
    d.planning = true;
    let k = s.knife.clone();
    s.spawn_with(async move { k.plan_content_install(id, v, title, icon).await }, |s, r| {
        if let Some(d) = s.content_ui.detail.as_mut() {
            d.planning = false;
            match r {
                Ok(p) => d.plan = Some(p),
                Err(e) => s.fail(&e),
            }
        }
    });
}

fn execute(s: &mut State) {
    let Some(plan) = s.content_ui.detail.as_ref().and_then(|d| d.plan.as_ref()).map(|p| p.id) else { return };
    let Some(id) = s.content_ui.id else { return };
    s.content_ui.detail = None;
    let noun = noun(s, id);
    s.call_task(
        move |k| k.execute_content_plan(plan),
        move |s, t| {
            if t.state == TaskState::Completed {
                let running = s.status(id) == Status::Running;
                s.success(if running { format!("Installed. Restart the server to load the new {noun}.") } else { "Installed".to_string() });
                if s.content_ui.id == Some(id) {
                    load_installed(s, id)
                }
            }
        },
    );
}

fn check_updates(s: &mut State) {
    let Some(id) = s.content_ui.id else { return };
    s.content_ui.checking = true;
    let plural = plural_noun(s, id);
    let k = s.knife.clone();
    s.spawn_with(async move { k.check_content_updates(id).await }, move |s, r| {
        s.content_ui.checking = false;
        match r {
            Ok(list) => {
                if list.is_empty() {
                    s.info(format!("All {plural} are up to date"));
                }
                s.content_ui.updates = list.into_iter().map(|u| (u.key.clone(), u)).collect();
                load_installed(s, id);
            }
            Err(e) => s.fail(&e),
        }
    });
}

fn update(s: &mut State, u: UpdateInfo) {
    let Some(id) = s.content_ui.id else { return };
    let k = s.knife.clone();
    s.spawn(async move { k.plan_content_update(id, u).await }, |s, plan| {
        s.content_ui.detail = Some(Detail { project: None, versions: Vec::new(), version_id: String::new(), loading: false, plan: Some(plan), planning: false });
    });
}

fn noun(s: &State, id: ServerId) -> &'static str {
    match s.server_by(id).and_then(|x| x.kind.content()) {
        Some(ContentKind::Mods) => "mod",
        _ => "plugin",
    }
}

fn plural_noun(s: &State, id: ServerId) -> &'static str {
    match noun(s, id) {
        "mod" => "mods",
        _ => "plugins",
    }
}

fn title(i: &InstalledItem) -> String {
    i.source.as_ref().map(|x| x.title.clone()).or(i.meta.name.clone()).unwrap_or_else(|| i.key.trim_end_matches(".jar").to_string())
}

fn compact(n: u64) -> String {
    match n {
        0..1000 => n.to_string(),
        1000..1_000_000 => format!("{:.1}k", n as f64 / 1e3),
        _ => format!("{:.1}M", n as f64 / 1e6),
    }
}

pub fn view(s: &State, u: &Ui, layer: &mut Vec<El>, srv: &ServerConfig) -> El {
    let id = srv.id;
    let c = &s.content_ui;
    let plural = plural_noun(s, id);
    let mut cap = plural.to_string();
    cap[..1].make_ascii_uppercase();

    let labels = vec![format!("Installed ({})", c.installed.len()), "Browse".to_string()];
    let mut bar = row().w_full().h(52.0).px(20.0).gap(10.0).center_y().child(ui::tabs(u, "content-tabs", &labels, if c.tab == CTab::Installed { 0 } else { 1 }, |s, i| {
        s.content_ui.tab = if i == 0 { CTab::Installed } else { CTab::Browse };
        if i == 1 && s.content_ui.hits.is_empty() {
            search(s, true)
        }
    }));
    bar = bar.child(el().grow(1.0));
    if c.tab == CTab::Installed {
        let n = c.updates.len();
        bar = bar
            .child(ui::small_button(u, "check-updates", if c.checking { "Checking..." } else if n > 0 { "Check again" } else { "Check for updates" }, Kind::Normal, !c.checking, check_updates))
            .child(ui::small_button_tx(u, "add-file", "Add file", Kind::Normal, true, move |_, tx| {
                tx.open_files(FileDialogOptions { title: "Add .jar files".into(), filters: vec![("Java archives".into(), vec!["jar".into()])], ..Default::default() }, move |s: &mut State, r, _| {
                    if let Ok(Some(paths)) = r {
                        s.call(move |k| k.add_local_content(id, &paths), move |s, added| {
                            s.success(format!("Added {}", added.len()));
                            load_installed(s, id)
                        });
                    }
                });
            }));
    } else {
        let providers: Vec<(String, String)> = c.providers.iter().map(|p| (format!("{p:?}"), format!("{p:?}"))).collect();
        if providers.len() > 1 {
            bar = bar.child(ui::select(u, s, layer, "provider", &providers, Some(&format!("{:?}", c.provider)), 130.0, |s, v| {
                s.content_ui.provider = if v == "Hangar" { Provider::Hangar } else { Provider::Modrinth };
                search(s, true)
            }));
        }
        let sorts = ui::opts([("Relevance", "Relevance"), ("Downloads", "Downloads"), ("Updated", "Recently updated")]);
        bar = bar.child(ui::select(u, s, layer, "sort", &sorts, Some(&format!("{:?}", c.sort)), 160.0, |s, v| {
            s.content_ui.sort = match v {
                "Downloads" => SearchSort::Downloads,
                "Updated" => SearchSort::Updated,
                _ => SearchSort::Relevance,
            };
            search(s, true)
        }));
    }
    let mut body = col().w_full().grow(1.0).shrink().min_h(0.0).child(bar).child(ui::divider(u));

    let mut list = col().w_full();
    match c.tab {
        CTab::Installed => {
            if !c.loaded {
                list = list.child(ui::empty(u, "Loading..."));
            } else if c.installed.is_empty() {
                list = list.child(ui::empty(u, format!("No {plural} installed. Browse to find some, or add a .jar file.")));
            }
            for (i, item) in c.installed.iter().enumerate() {
                let key = item.key.clone();
                let on = item.enabled;
                let mut meta = Vec::new();
                if let Some(v) = item.source.as_ref().map(|x| x.version_number.clone()).or(item.meta.version.clone()) {
                    meta.push(v);
                }
                meta.push(ui::bytes(item.size));
                if let Some(src) = &item.source {
                    meta.push(format!("{:?}", src.provider));
                }
                let mut r = row()
                    .key(format!("item-{i}"))
                    .w_full()
                    .min_h(52.0)
                    .px(20.0)
                    .py(6.0)
                    .gap(12.0)
                    .center_y()
                    .child(ui::switch(u, format!("item-{i}-enabled"), on, "Enabled", {
                        let key = key.clone();
                        move |s| {
                            let key = key.clone();
                            s.call(move |k| k.set_content_enabled(id, &key, !on), move |s, _| load_installed(s, id))
                        }
                    }))
                    .child(
                        col()
                            .grow(1.0)
                            .shrink()
                            .gap(1.0)
                            .child(ui::label(u, title(item)).color(if on { u.p.text } else { u.p.muted }))
                            .child(ui::muted(u, meta.join(" · "))),
                    );
                if let Some(up) = c.updates.get(&item.key) {
                    let up = up.clone();
                    r = r.child(ui::small_button(u, format!("item-{i}-update"), &format!("Update to {}", up.latest.version_number), Kind::Primary, true, move |s| update(s, up.clone())));
                }
                let name = title(item);
                r = r.child(ui::small_button(u, format!("item-{i}-remove"), "Remove", Kind::Ghost, true, move |s| {
                    let key = key.clone();
                    s.ask(
                        Confirm::new(format!("Remove {name}?"), "The file is moved to the trash. Its configuration folder is kept.", "Remove", move |s, _| {
                            let k2 = key.clone();
                            s.call(move |k| k.remove_content(id, &k2), move |s, _| {
                                s.content_ui.updates.remove(&key);
                                load_installed(s, id)
                            })
                        })
                        .danger(),
                    )
                }));
                list = list.child(r).child(ui::divider(u));
            }
        }
        CTab::Browse => {
            list = list.child(
                row()
                    .w_full()
                    .px(20.0)
                    .py(10.0)
                    .gap(8.0)
                    .child(ui::input_submit(u, "content-query", &c.query, &format!("Search {plural}"), |s| Some(&mut s.content_ui.query), |s| search(s, true)).grow(1.0))
                    .child(ui::button(u, "content-search", if c.searching { "Searching..." } else { "Search" }, Kind::Normal, !c.searching, |s| search(s, true))),
            );
            if c.hits.is_empty() && !c.searching {
                list = list.child(ui::empty(u, "No results"));
            }
            let installed_ids: Vec<&str> = c.installed.iter().filter_map(|i| i.source.as_ref().map(|x| x.project_id.as_str())).collect();
            for (i, h) in c.hits.iter().enumerate() {
                let pid = if h.provider == Provider::Hangar { h.slug.as_str() } else { h.id.as_str() };
                let installed = installed_ids.contains(&pid);
                let hit = h.clone();
                let mut r = row()
                    .key(format!("hit-{i}"))
                    .w_full()
                    .min_h(60.0)
                    .px(20.0)
                    .py(8.0)
                    .gap(12.0)
                    .center_y()
                    .child(
                        col()
                            .grow(1.0)
                            .shrink()
                            .gap(2.0)
                            .child(row().gap(8.0).center_y().child(ui::strong(u, h.title.clone())).child(ui::muted(u, format!("by {}", h.author))))
                            .child(ui::muted(u, h.description.clone()).max_lines(2))
                            .child(ui::muted(u, format!("{} downloads", compact(h.downloads)))),
                    );
                if installed {
                    r = r.child(rune::text("Installed").font(u.small()).color(u.p.ok));
                }
                r = r.child(ui::small_button(u, format!("hit-{i}-open"), if installed { "Versions" } else { "Install" }, if installed { Kind::Ghost } else { Kind::Normal }, true, move |s| open_project(s, hit.clone())));
                list = list.child(r).child(ui::divider(u));
            }
            if (c.hits.len() as u64) < c.total {
                list = list.child(row().w_full().py(12.0).center().child(ui::small_button(u, "load-more", if c.searching { "Loading..." } else { "Load more" }, Kind::Normal, !c.searching, |s| search(s, false))));
            }
        }
    }
    body = body.child(list.scroll(ScrollSpec { stick_bottom: false }).grow(1.0).shrink().min_h(0.0));

    if let Some(d) = &c.detail {
        detail_dialog(s, u, layer, d);
    }
    body
}

fn detail_dialog(s: &State, u: &Ui, layer: &mut Vec<El>, d: &Detail) {
    let title = d.project.as_ref().map(|p| p.title.clone()).unwrap_or_else(|| "Update".into());
    let mut b = col().w_full().gap(10.0);
    if let Some(p) = &d.project {
        b = b.child(ui::muted(u, p.description.clone()));
        if d.loading {
            b = b.child(ui::muted(u, "Loading versions..."));
        } else if d.versions.is_empty() {
            b = b.child(ui::note(u, u.p.warn, "No version of this project works with this server's Minecraft version and software."));
        } else if d.plan.is_none() {
            let o: Vec<(String, String)> = d
                .versions
                .iter()
                .map(|v| (v.id.clone(), format!("{}{}", v.version_number, if v.channel != "release" { format!(" ({})", v.channel) } else { String::new() })))
                .collect();
            b = b.child(ui::setting(
                u,
                "Version",
                None,
                ui::select(u, s, layer, "content-version", &o, Some(&d.version_id), 240.0, |s, v| {
                    if let Some(d) = s.content_ui.detail.as_mut() {
                        d.version_id = v.to_string();
                    }
                }),
            ));
        }
    }
    if let Some(plan) = &d.plan {
        b = b.child(ui::caption(u, "Will be installed"));
        for (i, item) in plan.items.iter().enumerate() {
            let mut line = format!("{} {}", item.title, item.version.version_number);
            if !item.requested {
                line.push_str("  (dependency)");
            }
            if let Some(r) = &item.replaces {
                line.push_str(&format!("  replaces {r}"));
            }
            b = b.child(row().key(format!("plan-{i}")).w_full().gap(8.0).child(ui::label(u, line).grow(1.0).shrink()).child(ui::muted(u, ui::bytes(item.version.file.size))));
        }
        for n in &plan.notes {
            b = b.child(ui::note(u, u.p.muted, n.clone()));
        }
        for p in &plan.problems {
            b = b.child(ui::note(u, u.p.err, p.clone()));
        }
    }
    let footer = row()
        .gap(8.0)
        .child(el().grow(1.0))
        .child(ui::button(u, "detail-cancel", "Cancel", Kind::Ghost, true, |s| s.content_ui.detail = None))
        .child(match &d.plan {
            Some(p) => ui::button(u, "detail-install", "Install", Kind::Primary, p.problems.is_empty() && !p.items.is_empty(), execute),
            None => ui::button(u, "detail-review", if d.planning { "Checking..." } else { "Review install" }, Kind::Primary, !d.planning && !d.version_id.is_empty(), prepare_install),
        });
    ui::dialog("content-detail", title).width(520.0).open(true).on_close(|s: &mut State| s.content_ui.detail = None).child(b).footer(footer).build(&u.k, layer);
}
