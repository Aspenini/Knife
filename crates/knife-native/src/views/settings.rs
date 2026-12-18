//! Per-server settings: server.properties pages, Java and memory, automation, software and
//! the folder. Edits collect in a form and are saved together from the bar at the bottom.

use crate::app::{Confirm, State, Tab};
use crate::ui::{self, Kind, Ui};
use knife_core::config::schema::{Field, FieldType};
use knife_core::java::JavaRuntime;
use knife_core::providers::{GameVersion, LoaderVersion};
use knife_core::{JavaChoice, JvmSettings, Overview, PropertiesView, ScheduleEntry, ScheduledAction, ServerConfig, ServerId, ServerPatch};
use rune::file_dialog::FileDialogOptions;
use rune::{col, el, row, El, ScrollSpec, TextEdit};
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    General,
    World,
    Players,
    Network,
    ResourcePack,
    Java,
    Automation,
    Software,
    Advanced,
}

impl Page {
    fn label(self) -> &'static str {
        match self {
            Page::General => "General",
            Page::World => "World",
            Page::Players => "Players",
            Page::Network => "Network",
            Page::ResourcePack => "Resource pack",
            Page::Java => "Java & memory",
            Page::Automation => "Automation",
            Page::Software => "Software",
            Page::Advanced => "Advanced",
        }
    }

    fn section(self) -> Option<&'static str> {
        match self {
            Page::General => Some("general"),
            Page::World => Some("world"),
            Page::Players => Some("players"),
            Page::Network => Some("network"),
            Page::ResourcePack => Some("resourcePack"),
            _ => None,
        }
    }

    pub fn for_server(proxy: bool) -> Vec<Page> {
        let mut p = Vec::new();
        if !proxy {
            p.extend([Page::General, Page::World, Page::Players]);
        }
        p.push(Page::Network);
        if !proxy {
            p.push(Page::ResourcePack);
        }
        p.extend([Page::Java, Page::Automation, Page::Software, Page::Advanced]);
        p
    }
}

pub struct ScheduleRow {
    pub entry: ScheduleEntry,
    pub time: TextEdit,
}

pub struct SettingsUi {
    pub id: ServerId,
    pub page: Page,
    pub props: Option<PropertiesView>,
    /// Edited text, number and secret properties.
    pub texts: HashMap<String, TextEdit>,
    /// Edited switches and choices.
    pub values: HashMap<String, String>,
    pub overview: Option<Overview>,
    pub java: Vec<JavaRuntime>,
    saved: ServerConfig,
    pub jvm: JvmSettings,
    pub jvm_args: TextEdit,
    pub server_args: TextEdit,
    pub auto_start: bool,
    pub restart_on_crash: bool,
    pub schedule: Vec<ScheduleRow>,
    pub proxy_port: TextEdit,
    pub versions: Option<Vec<GameVersion>>,
    pub loaders: Vec<LoaderVersion>,
    pub new_version: String,
    pub new_loader: String,
    pub saving: bool,
    pub hashing: bool,
}

fn pad(n: u8) -> String {
    format!("{n:02}")
}

fn parse_time(t: &str) -> Option<(u8, u8)> {
    let (h, m) = t.trim().split_once(':')?;
    let (h, m): (u8, u8) = (h.trim().parse().ok()?, m.trim().parse().ok()?);
    (h < 24 && m < 60).then_some((h, m))
}

impl SettingsUi {
    fn new(srv: &ServerConfig, page: Page) -> SettingsUi {
        SettingsUi {
            id: srv.id,
            page,
            props: None,
            texts: HashMap::new(),
            values: HashMap::new(),
            overview: None,
            java: Vec::new(),
            jvm: srv.jvm.clone(),
            jvm_args: TextEdit::new(ui::join_args(&srv.jvm.extra_args)),
            server_args: TextEdit::new(ui::join_args(&srv.server_args)),
            auto_start: srv.auto_start,
            restart_on_crash: srv.restart_on_crash,
            schedule: srv.schedule.iter().map(|e| ScheduleRow { entry: e.clone(), time: TextEdit::new(format!("{}:{}", pad(e.hour), pad(e.minute))) }).collect(),
            proxy_port: TextEdit::new(""),
            versions: None,
            loaders: Vec::new(),
            new_version: srv.version.clone(),
            new_loader: srv.build.clone().unwrap_or_default(),
            saving: false,
            hashing: false,
            saved: srv.clone(),
        }
    }

    fn set_props(&mut self, v: PropertiesView) {
        self.texts.clear();
        self.values.clear();
        for f in &v.fields {
            if matches!(f.ty, FieldType::Int { .. } | FieldType::Text { .. } | FieldType::Secret) {
                let cur = v.values.get(f.key).cloned().unwrap_or_else(|| f.default.clone());
                self.texts.insert(f.key.to_string(), TextEdit::new(&cur));
            }
        }
        self.props = Some(v);
    }

    fn original(&self, f: &Field) -> String {
        self.props.as_ref().and_then(|p| p.values.get(f.key).cloned()).unwrap_or_else(|| f.default.clone())
    }

    pub fn value(&self, f: &Field) -> String {
        if let Some(t) = self.texts.get(f.key) {
            return t.text.clone();
        }
        self.values.get(f.key).cloned().unwrap_or_else(|| self.original(f))
    }

    fn prop_changes(&self) -> HashMap<String, String> {
        let Some(p) = &self.props else { return HashMap::new() };
        p.fields.iter().filter_map(|f| {
            let v = self.value(f);
            (v != self.original(f)).then(|| (f.key.to_string(), v))
        }).collect()
    }

    fn schedule_entries(&self) -> Option<Vec<ScheduleEntry>> {
        self.schedule
            .iter()
            .map(|r| parse_time(&r.time.text).map(|(hour, minute)| ScheduleEntry { hour, minute, ..r.entry.clone() }))
            .collect()
    }

    fn server_dirty(&self) -> bool {
        let s = &self.saved;
        self.jvm.java != s.jvm.java
            || self.jvm.min_memory_mb != s.jvm.min_memory_mb
            || self.jvm.max_memory_mb != s.jvm.max_memory_mb
            || self.jvm.optimized_flags != s.jvm.optimized_flags
            || ui::split_args(&self.jvm_args.text) != s.jvm.extra_args
            || ui::split_args(&self.server_args.text) != s.server_args
            || self.auto_start != s.auto_start
            || self.restart_on_crash != s.restart_on_crash
            || self.schedule_entries().as_ref() != Some(&s.schedule)
    }

    pub fn dirty(&self) -> bool {
        !self.prop_changes().is_empty() || self.server_dirty()
    }
}

fn form(s: &mut State) -> Option<&mut SettingsUi> {
    s.settings_ui.as_mut()
}

pub fn load(s: &mut State, id: ServerId) {
    let Some(srv) = s.server_by(id).cloned() else { return };
    let page = s.settings_ui.as_ref().filter(|f| f.id == id).map(|f| f.page);
    let proxy = srv.kind.is_proxy();
    let pages = Page::for_server(proxy);
    let page = page.filter(|p| pages.contains(p)).unwrap_or(pages[0]);
    let mut next = SettingsUi::new(&srv, page);
    // Keep what was already loaded on screen while it reloads, so nothing flashes.
    if let Some(old) = s.settings_ui.take().filter(|f| f.id == id) {
        if let Some(p) = old.props {
            next.set_props(p);
        }
        next.overview = old.overview;
        next.java = old.java;
        next.versions = old.versions;
        next.loaders = old.loaders;
    }
    s.settings_ui = Some(next);
    if !proxy {
        s.call(move |k| k.properties(id), move |s, v| {
            if let Some(f) = form(s).filter(|f| f.id == id) {
                f.set_props(v)
            }
        });
    }
    load_overview(s, id);
    let k = s.knife.clone();
    s.spawn(async move { Ok(k.java_runtimes(false).await) }, move |s, r| {
        if let Some(f) = form(s).filter(|f| f.id == id) {
            f.java = r
        }
    });
    if page == Page::Software {
        load_versions(s);
    }
}

fn load_overview(s: &mut State, id: ServerId) {
    let k = s.knife.clone();
    s.spawn(async move { k.overview(id).await }, move |s, o| {
        if let Some(f) = form(s).filter(|f| f.id == id) {
            f.proxy_port = TextEdit::new(o.port.map(|p| p.to_string()).unwrap_or_default());
            f.overview = Some(o);
        }
    });
}

fn set_page(s: &mut State, page: Page) {
    if let Some(f) = form(s) {
        f.page = page;
    }
    if page == Page::Software {
        load_versions(s);
    }
}

fn load_versions(s: &mut State) {
    let Some(srv) = s.server().cloned() else { return };
    if s.settings_ui.as_ref().is_some_and(|f| f.versions.is_some()) {
        return;
    }
    let (id, kind) = (srv.id, srv.kind);
    let snapshots = s.settings.show_snapshots;
    let k = s.knife.clone();
    s.spawn(async move { k.game_versions(kind).await }, move |s, list| {
        let cur = s.server_by(id).map(|x| x.version.clone()).unwrap_or_default();
        if let Some(f) = form(s).filter(|f| f.id == id) {
            f.versions = Some(list.into_iter().filter(|v| v.stable || snapshots || v.id == cur).collect());
        }
        load_loaders(s);
    });
}

fn load_loaders(s: &mut State) {
    let Some(srv) = s.server().cloned() else { return };
    if !srv.kind.has_loader_versions() {
        return;
    }
    let Some(version) = s.settings_ui.as_ref().map(|f| f.new_version.clone()) else { return };
    let (id, kind) = (srv.id, srv.kind);
    let k = s.knife.clone();
    let v2 = version.clone();
    s.spawn(async move { k.loader_versions(kind, &v2).await }, move |s, l| {
        let current = s.server_by(id).filter(|x| x.version == version).and_then(|x| x.build.clone());
        if let Some(f) = form(s).filter(|f| f.id == id && f.new_version == version) {
            f.new_loader = current.or_else(|| l.iter().find(|x| x.recommended).or(l.first()).map(|x| x.id.clone())).unwrap_or_default();
            f.loaders = l;
        }
    });
}

fn save(s: &mut State) {
    let Some(f) = s.settings_ui.as_mut() else { return };
    let id = f.id;
    let props = f.prop_changes();
    let patch = if f.server_dirty() {
        let Some(schedule) = f.schedule_entries() else {
            s.fail(&knife_core::Error::validation("schedule", "Times must look like 04:30."));
            return;
        };
        Some(ServerPatch {
            jvm: Some(JvmSettings { extra_args: ui::split_args(&f.jvm_args.text), ..f.jvm.clone() }),
            server_args: Some(ui::split_args(&f.server_args.text)),
            auto_start: Some(f.auto_start),
            restart_on_crash: Some(f.restart_on_crash),
            schedule: Some(schedule),
        })
    } else {
        None
    };
    f.saving = true;
    let running = s.status(id).is_active();
    let props_changed = !props.is_empty();
    s.spawn_with(
        crate::app::blocking({
            let k = s.knife.clone();
            move || {
                if !props.is_empty() {
                    k.update_properties(id, props)?;
                }
                if let Some(p) = patch {
                    k.update_server(id, p)?;
                }
                Ok(())
            }
        }),
        move |s, r| {
            match r {
                Ok(()) => {
                    s.success(if running && props_changed { "Saved. Restart the server to apply." } else { "Settings saved" });
                    load(s, id);
                }
                Err(e) => {
                    if let Some(f) = form(s) {
                        f.saving = false;
                    }
                    s.fail(&e)
                }
            }
        },
    );
}

fn change_software(s: &mut State) {
    let Some(srv) = s.server().cloned() else { return };
    let Some(f) = s.settings_ui.as_ref() else { return };
    let (version, loader) = (f.new_version.clone(), f.new_loader.clone());
    let same = version == srv.version;
    let body = if same {
        "The server software is downloaded again and replaced. Worlds, settings and plugins are kept."
    } else {
        "The server software is replaced. Worlds are kept, but changing versions can make a world or its plugins incompatible. Back up the server first if unsure."
    };
    let id = srv.id;
    let loader = srv.kind.has_loader_versions().then_some(loader).filter(|l| !l.is_empty());
    s.ask(Confirm::new(
        if same { "Reinstall server software?".to_string() } else { format!("Switch to {version}?") },
        body,
        "Continue",
        move |s, _| {
            s.call_task(
                move |k| k.change_software(id, version, loader),
                |s, t| {
                    if t.state == knife_core::tasks::TaskState::Completed {
                        s.success("Server software installed")
                    }
                },
            )
        },
    ));
}

// ---- view ---------------------------------------------------------------------------

fn field_control(s: &State, u: &Ui, layer: &mut Vec<El>, f: &Field, form: &SettingsUi) -> El {
    let key = f.key.to_string();
    match &f.ty {
        FieldType::Bool => {
            let on = form.value(f) == "true";
            ui::switch(u, format!("prop-{key}"), on, f.label, move |s| {
                if let Some(form) = s.settings_ui.as_mut() {
                    form.values.insert(key.clone(), if on { "false" } else { "true" }.into());
                }
            })
        }
        FieldType::Choice { options, .. } => {
            let cur = form.value(f);
            let mut o: Vec<(String, String)> = options.iter().map(|c| (c.value.clone(), c.label.clone())).collect();
            if !o.iter().any(|(v, _)| *v == cur) && !cur.is_empty() {
                o.push((cur.clone(), cur.clone()));
            }
            ui::select(u, s, layer, &format!("prop-{key}"), &o, Some(&cur), 200.0, move |s, v| {
                if let Some(form) = s.settings_ui.as_mut() {
                    form.values.insert(key.clone(), v.to_string());
                }
            })
        }
        _ => {
            let Some(edit) = form.texts.get(f.key) else { return el() };
            let lens_key = key.clone();
            ui::input(u, format!("prop-{key}"), edit, &f.default, move |s| s.settings_ui.as_mut().and_then(|form| form.texts.get_mut(lens_key.as_str())))
                .w(if matches!(f.ty, FieldType::Int { .. }) { 120.0 } else { 260.0 })
        }
    }
}

pub fn view(s: &State, u: &Ui, layer: &mut Vec<El>, srv: &ServerConfig) -> El {
    let Some(f) = s.settings_ui.as_ref().filter(|f| f.id == srv.id) else { return ui::empty(u, "Loading...") };
    let proxy = srv.kind.is_proxy();
    let id = srv.id;

    let mut nav = col().key("settings-nav").w(180.0).h_full().padding(8.0).gap(2.0);
    for p in Page::for_server(proxy) {
        let on = p == f.page;
        nav = nav.child(
            row()
                .key(format!("page-{p:?}"))
                .w_full()
                .h(30.0)
                .px(10.0)
                .center_y()
                .radius(5.0)
                .fill(if on { u.p.subtle } else { u.p.bg })
                .hover_fill(if on { u.p.subtle } else { u.p.hover })
                .role("button")
                .label(p.label())
                .focusable(true)
                .on_press(move |s: &mut State| set_page(s, p))
                .child(rune::text(p.label()).font(u.body()).color(if on { u.p.text } else { u.p.muted })),
        );
    }

    let mut page = col().key(format!("settings-{:?}", f.page)).w_full().max_w(720.0).px(32.0).py(24.0).gap(2.0);
    page = page.child(ui::heading(u, f.page.label()).mb(10.0));

    match (f.page.section(), f.page) {
        (Some(section), p) if !(proxy && p == Page::Network) => match &f.props {
            None => page = page.child(ui::muted(u, "Loading...")),
            Some(props) => {
                if !props.exists {
                    page = page.child(ui::note(u, u.p.muted, "The server creates its full configuration on first start. Values set here are used when it does.").mb(8.0));
                }
                if p == Page::General {
                    let has_icon = f.overview.as_ref().is_some_and(|o| o.has_icon);
                    let mut c = row().gap(8.0).center_y();
                    c = c.child(ui::small_button_tx(u, "icon-pick", if has_icon { "Change" } else { "Choose image" }, Kind::Normal, true, move |_, tx| {
                        let opts = FileDialogOptions { title: "Choose a server icon".into(), filters: vec![("Images".into(), ["png", "jpg", "jpeg", "gif", "webp", "bmp"].map(String::from).to_vec())], ..Default::default() };
                        tx.open_file(opts, move |s: &mut State, r, _| {
                            if let Ok(Some(path)) = r {
                                s.call(move |k| k.set_server_icon(id, &path), move |s, _| {
                                    s.success("Icon set");
                                    load_overview(s, id)
                                });
                            }
                        });
                    }));
                    if has_icon {
                        c = c.child(ui::small_button(u, "icon-remove", "Remove", Kind::Ghost, true, move |s| {
                            s.call(move |k| k.remove_server_icon(id), move |s, _| load_overview(s, id))
                        }));
                    }
                    page = page.child(ui::setting(
                        u,
                        "Server icon",
                        Some(if has_icon { "A custom icon is set. It is shown in the multiplayer server list." } else { "Shown in the multiplayer server list. Any image is resized to 64×64." }),
                        c,
                    ));
                }
                for field in props.fields.iter().filter(|x| x.section == section) {
                    let ctl = field_control(s, u, layer, field, f);
                    page = page.child(ui::setting(u, field.label, field.help, ctl));
                }
                if p == Page::World {
                    page = page.child(
                        row()
                            .mt(12.0)
                            .w_full()
                            .gap(12.0)
                            .center_y()
                            .child(ui::muted(u, "Seeds, world types, game rules and switching between worlds are in the Worlds tab.").grow(1.0).shrink())
                            .child(ui::small_button(u, "open-worlds", "Open Worlds", Kind::Normal, true, |s| s.set_tab(Tab::Worlds))),
                    );
                }
                if p == Page::ResourcePack {
                    page = page.child(row().mt(8.0).w_full().child(el().grow(1.0)).child(ui::small_button(u, "sha1", if f.hashing { "Computing..." } else { "Compute SHA-1 from URL" }, Kind::Normal, !f.hashing, move |s| {
                        let url = s.settings_ui.as_ref().and_then(|f| f.texts.get("resource-pack").map(|t| t.text.trim().to_string())).unwrap_or_default();
                        if url.is_empty() {
                            s.fail(&knife_core::Error::validation("resource-pack", "Enter the resource pack URL first"));
                            return;
                        }
                        if let Some(f) = form(s) {
                            f.hashing = true;
                        }
                        let k = s.knife.clone();
                        s.spawn_with(async move { k.resource_pack_sha1(&url).await }, |s, r| {
                            if let Some(f) = form(s) {
                                f.hashing = false;
                                if let Ok(h) = &r {
                                    f.texts.insert("resource-pack-sha1".into(), TextEdit::new(h));
                                }
                            }
                            if let Err(e) = r {
                                s.fail(&e)
                            }
                        });
                    })));
                }
            }
        },
        (_, Page::Network) => {
            let saved = f.overview.as_ref().and_then(|o| o.port).map(|p| p.to_string()).unwrap_or_default();
            let changed = f.proxy_port.text.trim() != saved;
            page = page
                .child(ui::setting(
                    u,
                    "Port",
                    Some("Players connect to the proxy on this port."),
                    row()
                        .gap(8.0)
                        .center_y()
                        .child(ui::input(u, "proxy-port", &f.proxy_port, "25577", |s| s.settings_ui.as_mut().map(|f| &mut f.proxy_port)).w(110.0))
                        .child(ui::small_button(u, "proxy-port-save", "Save", Kind::Normal, changed, move |s| {
                            let Some(port) = s.settings_ui.as_ref().and_then(|f| f.proxy_port.text.trim().parse::<u16>().ok()) else {
                                s.fail(&knife_core::Error::validation("port", "Enter a port between 1 and 65535"));
                                return;
                            };
                            s.call(move |k| k.set_proxy_port(id, port), move |s, _| {
                                s.success("Port saved");
                                load_overview(s, id)
                            });
                        })),
                ))
                .child(ui::muted(u, "Backend servers and forwarding are configured in the Network tab.").mt(8.0));
        }
        (_, Page::Java) => page = java_page(s, u, layer, f, page),
        (_, Page::Automation) => page = automation_page(s, u, layer, f, page),
        (_, Page::Software) => page = software_page(s, u, layer, srv, f, page),
        (_, Page::Advanced) => {
            let path = srv.path.clone();
            page = page.child(ui::setting(
                u,
                "Folder",
                Some(&srv.path.display().to_string()),
                ui::small_button_tx(u, "open-folder", "Open", Kind::Normal, true, move |s, tx| ui::open_path(s, tx, &path)),
            ));
            if let Some(o) = &f.overview {
                page = page.child(ui::setting(u, "Disk usage", None, ui::label(u, ui::bytes(o.disk_bytes))));
            }
            let eula = if proxy {
                ui::label(u, "Not required")
            } else if f.overview.as_ref().is_some_and(|o| o.eula_accepted) {
                ui::label(u, "Accepted")
            } else {
                ui::small_button(u, "eula-review", "Review", Kind::Normal, true, move |s| s.eula_for = Some(id))
            };
            page = page
                .child(ui::setting(u, "Minecraft EULA", Some("Required by Mojang before a server can run."), eula))
                .child(ui::setting(
                    u,
                    "Remove server",
                    Some("Remove from Knife, optionally moving its files to the trash."),
                    ui::small_button(u, "remove-server", "Remove", Kind::Danger, s.stopped(id), move |s| s.remove_server(id)),
                ));
        }
        _ => {}
    }

    let mut main = col().grow(1.0).shrink().min_w(0.0).h_full().child(page.scroll(ScrollSpec { stick_bottom: false }).grow(1.0).shrink().min_h(0.0).w_full());
    if f.dirty() {
        main = main.child(
            row()
                .key("save-bar")
                .w_full()
                .h(52.0)
                .px(20.0)
                .gap(8.0)
                .center_y()
                .fill(u.p.card)
                .child(ui::muted(u, "Unsaved changes").grow(1.0))
                .child(ui::button(u, "discard", "Discard", Kind::Ghost, !f.saving, move |s| load(s, id)))
                .child(ui::button(u, "save", if f.saving { "Saving..." } else { "Save" }, Kind::Primary, !f.saving, save)),
        );
    }
    row().w_full().grow(1.0).shrink().min_h(0.0).child(nav).child(el().w(1.0).h_full().fill(u.p.border)).child(main)
}

fn java_page(s: &State, u: &Ui, layer: &mut Vec<El>, f: &SettingsUi, mut page: El) -> El {
    let total_mb = (s.info.total_memory / 1_048_576) as u32;
    let total_mb = if total_mb == 0 { 16384 } else { total_mb };
    let max = ((total_mb as f32 * 0.85 / 256.0).floor() * 256.0).max(1024.0);
    let mem = f.jvm.max_memory_mb;
    page = page.child(ui::setting(
        u,
        "Memory",
        Some("Maximum memory the server may use. Leave room for your operating system."),
        row()
            .gap(12.0)
            .center_y()
            .child(
                rune_kit::Slider::new("memory", mem as f32)
                    .range(512.0..=max)
                    .step(256.0)
                    .hide_label()
                    .label("Memory")
                    .width(220.0)
                    .on_change(|s: &mut State, v, _| {
                        if let Some(f) = s.settings_ui.as_mut() {
                            f.jvm.max_memory_mb = v.round() as u32;
                            f.jvm.min_memory_mb = f.jvm.min_memory_mb.min(f.jvm.max_memory_mb);
                        }
                    })
                    .build(&u.k),
            )
            .child(ui::label(u, ui::memory(mem)).w(64.0)),
    ));
    let mins: Vec<(String, String)> = [512u32, 1024, 2048, 4096, 8192].iter().filter(|m| **m <= mem).map(|m| (m.to_string(), ui::memory(*m))).collect();
    page = page.child(ui::setting(
        u,
        "Initial memory",
        Some("Memory reserved at startup."),
        ui::select(u, s, layer, "min-memory", &mins, Some(&f.jvm.min_memory_mb.to_string()), 140.0, |s, v| {
            if let (Some(f), Ok(m)) = (s.settings_ui.as_mut(), v.parse()) {
                f.jvm.min_memory_mb = m
            }
        }),
    ));

    let auto_hint = match (&f.overview.as_ref().and_then(|o| o.java.as_ref()), f.overview.as_ref().and_then(|o| o.java_requirement.as_ref())) {
        (Some(j), _) => format!(" (Java {})", j.major),
        (None, Some(r)) => format!(" (needs {})", r.min),
        _ => String::new(),
    };
    let mut java: Vec<(String, String)> = vec![("auto".into(), format!("Automatic{auto_hint}"))];
    for r in &f.java {
        let who = if r.managed { "Knife".to_string() } else { r.vendor.clone().unwrap_or_default() };
        java.push((r.path.display().to_string(), format!("Java {} {}", r.version, if who.is_empty() { String::new() } else { format!("· {who}") })));
    }
    let current = match &f.jvm.java {
        JavaChoice::Auto => "auto".to_string(),
        JavaChoice::Custom { path } => {
            let p = path.display().to_string();
            if !java.iter().any(|(v, _)| *v == p) {
                java.push((p.clone(), p.clone()));
            }
            p
        }
    };
    let help = match f.overview.as_ref().and_then(|o| o.java_requirement.as_ref()) {
        Some(r) => match r.max {
            Some(max) if max != r.min => format!("This version needs Java {} to {max}.", r.min),
            _ => format!("This version needs Java {} or newer.", r.min),
        },
        None => "Automatic picks a compatible runtime, downloading one if needed.".into(),
    };
    page = page.child(ui::setting(
        u,
        "Java runtime",
        Some(&help),
        row()
            .gap(6.0)
            .center_y()
            .child(ui::select(u, s, layer, "java", &java, Some(&current), 240.0, |s, v| {
                if let Some(f) = s.settings_ui.as_mut() {
                    f.jvm.java = if v == "auto" { JavaChoice::Auto } else { JavaChoice::Custom { path: v.into() } };
                }
            }))
            .child(ui::small_button_tx(u, "java-browse", "Browse", Kind::Ghost, true, |_, tx| {
                tx.open_file(FileDialogOptions { title: "Select the java executable".into(), ..Default::default() }, |s: &mut State, r, _| {
                    if let (Ok(Some(path)), Some(f)) = (r, s.settings_ui.as_mut()) {
                        f.jvm.java = JavaChoice::Custom { path };
                    }
                });
            })),
    ));
    let opt = f.jvm.optimized_flags;
    page = page
        .child(ui::setting(
            u,
            "Optimized garbage collection",
            Some("Recommended G1 settings that reduce lag spikes."),
            ui::switch(u, "optimized-flags", opt, "Optimized garbage collection", move |s| {
                if let Some(f) = s.settings_ui.as_mut() {
                    f.jvm.optimized_flags = !opt
                }
            }),
        ))
        .child(ui::setting_stacked(
            u,
            "Additional JVM arguments",
            Some("Advanced. Separated by spaces."),
            ui::input(u, "jvm-args", &f.jvm_args, "-Dexample=true", |s| s.settings_ui.as_mut().map(|f| &mut f.jvm_args)).w_full(),
        ))
        .child(ui::setting_stacked(
            u,
            "Server arguments",
            Some("Passed to the server after the jar."),
            ui::input(u, "server-args", &f.server_args, "--forceUpgrade", |s| s.settings_ui.as_mut().map(|f| &mut f.server_args)).w_full(),
        ));
    page
}

fn automation_page(s: &State, u: &Ui, layer: &mut Vec<El>, f: &SettingsUi, mut page: El) -> El {
    let (auto, crash) = (f.auto_start, f.restart_on_crash);
    page = page
        .child(ui::setting(
            u,
            "Start with Knife",
            Some("Start this server when Knife opens."),
            ui::switch(u, "auto-start", auto, "Start with Knife", move |s| {
                if let Some(f) = s.settings_ui.as_mut() {
                    f.auto_start = !auto
                }
            }),
        ))
        .child(ui::setting(
            u,
            "Restart after a crash",
            Some("Up to three automatic restarts within ten minutes."),
            ui::switch(u, "restart-on-crash", crash, "Restart after a crash", move |s| {
                if let Some(f) = s.settings_ui.as_mut() {
                    f.restart_on_crash = !crash
                }
            }),
        ));
    page = page.child(
        row()
            .mt(16.0)
            .mb(6.0)
            .w_full()
            .gap(12.0)
            .center_y()
            .child(
                col()
                    .grow(1.0)
                    .shrink()
                    .gap(2.0)
                    .child(ui::label(u, "Schedule"))
                    .child(ui::muted(u, "Daily actions in local time, as HH:MM. Players are warned 10 seconds before a restart or stop. What a backup includes is set in the Backups tab.")),
            )
            .child(ui::small_button(u, "schedule-add", "Add", Kind::Normal, true, |s| {
                if let Some(f) = s.settings_ui.as_mut() {
                    f.schedule.push(ScheduleRow {
                        entry: ScheduleEntry { id: uuid::Uuid::new_v4(), enabled: true, action: ScheduledAction::Restart, hour: 4, minute: 0 },
                        time: TextEdit::new("04:00"),
                    });
                }
            })),
    );
    if f.schedule.is_empty() {
        page = page.child(ui::note(u, u.p.muted, "No scheduled actions"));
    }
    let actions = ui::opts([("restart", "Restart"), ("stop", "Stop"), ("start", "Start"), ("backup", "Back up")]);
    for (i, r) in f.schedule.iter().enumerate() {
        let on = r.entry.enabled;
        let cur = match r.entry.action {
            ScheduledAction::Restart => "restart",
            ScheduledAction::Stop => "stop",
            ScheduledAction::Start => "start",
            ScheduledAction::Backup => "backup",
        };
        let bad = parse_time(&r.time.text).is_none();
        page = page.child(
            row()
                .key(format!("schedule-{i}"))
                .w_full()
                .py(6.0)
                .gap(10.0)
                .center_y()
                .child(ui::switch(u, format!("schedule-{i}-on"), on, "Enabled", move |s| {
                    if let Some(r) = s.settings_ui.as_mut().and_then(|f| f.schedule.get_mut(i)) {
                        r.entry.enabled = !on
                    }
                }))
                .child(ui::select(u, s, layer, &format!("schedule-{i}-action"), &actions, Some(cur), 130.0, move |s, v| {
                    if let Some(r) = s.settings_ui.as_mut().and_then(|f| f.schedule.get_mut(i)) {
                        r.entry.action = match v {
                            "stop" => ScheduledAction::Stop,
                            "start" => ScheduledAction::Start,
                            "backup" => ScheduledAction::Backup,
                            _ => ScheduledAction::Restart,
                        }
                    }
                }))
                .child(ui::muted(u, "at"))
                .child(ui::input(u, format!("schedule-{i}-time"), &r.time, "04:00", move |s| s.settings_ui.as_mut().and_then(|f| f.schedule.get_mut(i)).map(|r| &mut r.time)).w(80.0))
                .child(if bad { ui::muted(u, "Use HH:MM").color(u.p.err) } else { el() })
                .child(el().grow(1.0))
                .child(ui::small_button(u, format!("schedule-{i}-remove"), "Remove", Kind::Ghost, true, move |s| {
                    if let Some(f) = s.settings_ui.as_mut() {
                        if i < f.schedule.len() {
                            f.schedule.remove(i);
                        }
                    }
                })),
        );
    }
    page
}

fn software_page(s: &State, u: &Ui, layer: &mut Vec<El>, srv: &ServerConfig, f: &SettingsUi, mut page: El) -> El {
    let name = s.kind_info(srv.kind).map(|k| k.name).unwrap_or("Server");
    page = page.child(ui::setting(u, "Software", None, ui::label(u, format!("{name} {}{}", srv.version, srv.build.as_ref().map(|b| format!(" · {b}")).unwrap_or_default()))));
    if srv.kind != knife_core::ServerKind::BungeeCord {
        let ctl = match &f.versions {
            None => ui::muted(u, "Loading versions..."),
            Some(list) => {
                let o: Vec<(String, String)> = list.iter().map(|v| (v.id.clone(), if v.stable { v.id.clone() } else { format!("{} (snapshot)", v.id) })).collect();
                ui::select(u, s, layer, "software-version", &o, Some(&f.new_version), 200.0, |s, v| {
                    if let Some(f) = s.settings_ui.as_mut() {
                        f.new_version = v.to_string();
                        f.loaders.clear();
                    }
                    load_loaders(s);
                })
            }
        };
        page = page.child(ui::setting(u, "Version", None, ctl));
    }
    if srv.kind.has_loader_versions() {
        let o: Vec<(String, String)> = f
            .loaders
            .iter()
            .map(|l| (l.id.clone(), format!("{}{}", l.id, if l.recommended { " (recommended)" } else if !l.stable { " (beta)" } else { "" })))
            .collect();
        page = page.child(ui::setting(
            u,
            "Loader version",
            None,
            ui::select(u, s, layer, "software-loader", &o, Some(&f.new_loader), 200.0, |s, v| {
                if let Some(f) = s.settings_ui.as_mut() {
                    f.new_loader = v.to_string()
                }
            }),
        ));
    }
    let switching = f.new_version != srv.version;
    let enabled = !f.new_version.is_empty() && !s.busy(srv.id);
    page.child(row().mt(12.0).w_full().child(el().grow(1.0)).child(ui::button(
        u,
        "change-software",
        &if switching { format!("Switch to {}", f.new_version) } else { "Reinstall".to_string() },
        if switching { Kind::Primary } else { Kind::Normal },
        enabled,
        change_software,
    )))
}

