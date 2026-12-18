//! Dialogs: new server, modpack import, importing existing servers, app settings, the
//! Minecraft EULA, quitting with servers running, and the shared yes/no question.

use crate::app::{State, ToastKind};
use crate::ui::{self, Kind, Ui};
use knife_core::import::{Detected, ForkEntry};
use knife_core::java::JavaRuntime;
use knife_core::modpack::ServerSupport;
use knife_core::providers::{GameVersion, LoaderVersion};
use knife_core::tasks::TaskState;
use knife_core::{CreateFromModpack, CreateServer, ImportServer, JavaChoice, ModpackPreview, ServerId, ServerKind, Theme};
use rune::file_dialog::FileDialogOptions;
use rune::{col, el, row, El, ScrollSpec, TextEdit, Tx};
use rune_kit::{Select, SelectOption};
use std::path::PathBuf;
use uuid::Uuid;

pub enum Dialog {
    Create(Box<CreateForm>),
    Modpack(Box<ModpackForm>),
    Import(Box<ImportForm>),
    Settings(Box<AppSettingsForm>),
    Quit,
}

fn total_mb(s: &State) -> u32 {
    match (s.info.total_memory / 1_048_576) as u32 {
        0 => 8192,
        n => n,
    }
}

/// The largest memory to offer: 85% of the machine, rounded down to 512 MB.
fn max_mb(s: &State) -> u32 {
    ((total_mb(s) as f32 * 0.85 / 512.0).floor() as u32 * 512).max(1024)
}

fn memory_options(s: &State) -> Vec<(String, String)> {
    let max = max_mb(s);
    [512u32, 1024, 1536, 2048, 3072, 4096, 6144, 8192, 10240, 12288, 16384, 20480, 24576, 32768].iter().filter(|m| **m <= max).map(|m| (m.to_string(), ui::memory(*m))).collect()
}

fn unique_name(s: &State, base: &str) -> String {
    let base = if base.trim().is_empty() { "Server" } else { base.trim() };
    let taken = |n: &str| s.servers.iter().any(|x| x.name.eq_ignore_ascii_case(n));
    let mut n = base.to_string();
    let mut i = 2;
    while taken(&n) {
        n = format!("{base} ({i})");
        i += 1;
    }
    n
}

fn kind_id(k: ServerKind) -> String {
    format!("{k:?}")
}

fn kind_select(s: &State, u: &Ui, layer: &mut Vec<El>, key: &str, current: ServerKind, include_legacy: bool, choose: impl Fn(&mut State, ServerKind) + Clone + 'static) -> El {
    let mut options = Vec::new();
    for (group, pick) in [("Servers", 0), ("Proxies", 1), ("Legacy", 2)] {
        for k in &s.kinds {
            let g = if k.legacy { 2 } else if k.proxy { 1 } else { 0 };
            if g == pick && (include_legacy || !k.legacy) {
                options.push(SelectOption::new(kind_id(k.kind), k.name).group(group).detail(k.description));
            }
        }
    }
    let k1 = key.to_string();
    let kinds: Vec<ServerKind> = s.kinds.iter().map(|k| k.kind).collect();
    Select::options(key, options)
        .current(Some(kind_id(current).as_str()))
        .width(260.0)
        .open(s.open.as_deref() == Some(key))
        .on_toggle(move |s: &mut State| s.toggle_popup(&k1))
        .on_close(|s: &mut State| s.open = None)
        .on_choose(move |s: &mut State, v: &str, _| {
            s.open = None;
            if let Some(k) = kinds.iter().find(|k| kind_id(**k) == v) {
                choose(s, *k)
            }
        })
        .build(&u.k, layer)
}

// ---- new server -----------------------------------------------------------------------

pub struct CreateForm {
    pub kind: ServerKind,
    pub name: TextEdit,
    /// The name Knife suggested; replaced while the user has not typed their own.
    auto_name: String,
    pub versions: Option<Vec<GameVersion>>,
    pub version: String,
    pub loaders: Vec<LoaderVersion>,
    pub loader: String,
    pub memory_mb: u32,
    pub port: TextEdit,
    pub eula: bool,
    pub creating: bool,
    pub error: Option<String>,
}

fn create_form(s: &mut State) -> Option<&mut CreateForm> {
    match &mut s.dialog {
        Some(Dialog::Create(f)) => Some(f),
        _ => None,
    }
}

pub fn open_create(s: &mut State) {
    s.open = None;
    s.dialog = Some(Dialog::Create(Box::new(CreateForm {
        kind: ServerKind::Paper,
        name: TextEdit::new(""),
        auto_name: String::new(),
        versions: None,
        version: String::new(),
        loaders: Vec::new(),
        loader: String::new(),
        memory_mb: s.settings.default_memory_mb,
        port: TextEdit::new(""),
        eula: false,
        creating: false,
        error: None,
    })));
    set_kind(s, ServerKind::Paper);
}

fn suggest_name(s: &mut State) {
    let Some(f) = create_form(s) else { return };
    if f.name.text != f.auto_name {
        return;
    }
    let (kind, version) = (f.kind, f.version.clone());
    let base = format!("{}{}", kind.name(), if version.is_empty() || version == "latest" { String::new() } else { format!(" {version}") });
    let name = unique_name(s, &base);
    if let Some(f) = create_form(s) {
        f.name = TextEdit::new(&name);
        f.auto_name = name;
    }
}

fn set_kind(s: &mut State, kind: ServerKind) {
    let memory = if kind.is_proxy() { 1024 } else { s.settings.default_memory_mb };
    let port = s.knife.next_free_port(kind.default_port());
    let Some(f) = create_form(s) else { return };
    f.kind = kind;
    f.versions = None;
    f.version.clear();
    f.loaders.clear();
    f.loader.clear();
    f.memory_mb = memory;
    f.port = TextEdit::new(port.to_string());
    f.error = None;
    suggest_name(s);
    let snapshots = s.settings.show_snapshots;
    let k = s.knife.clone();
    s.spawn_with(async move { k.game_versions(kind).await }, move |s, r| {
        let Some(f) = create_form(s).filter(|f| f.kind == kind) else { return };
        match r {
            Ok(list) => {
                f.version = list.iter().find(|v| v.stable).or(list.first()).map(|v| v.id.clone()).unwrap_or_default();
                f.versions = Some(list.into_iter().filter(|v| v.stable || snapshots).collect());
                suggest_name(s);
                load_create_loaders(s);
            }
            Err(e) => {
                f.versions = Some(Vec::new());
                f.error = Some(e.to_string());
            }
        }
    });
}

fn load_create_loaders(s: &mut State) {
    let Some(f) = create_form(s) else { return };
    if !f.kind.has_loader_versions() || f.version.is_empty() {
        return;
    }
    let (kind, version) = (f.kind, f.version.clone());
    f.loaders.clear();
    f.loader.clear();
    let k = s.knife.clone();
    let v2 = version.clone();
    s.spawn(async move { k.loader_versions(kind, &v2).await }, move |s, l| {
        if let Some(f) = create_form(s).filter(|f| f.kind == kind && f.version == version) {
            f.loader = l.iter().find(|x| x.recommended).or(l.iter().find(|x| x.stable)).or(l.first()).map(|x| x.id.clone()).unwrap_or_default();
            f.loaders = l;
        }
    });
}

fn can_create(s: &State, f: &CreateForm) -> bool {
    let name = f.name.text.trim();
    !name.is_empty()
        && !s.servers.iter().any(|x| x.name.eq_ignore_ascii_case(name))
        && !f.version.is_empty()
        && (!f.kind.has_loader_versions() || !f.loader.is_empty())
        && (f.kind.is_proxy() || f.eula)
        && !f.creating
}

fn create(s: &mut State) {
    let Some(f) = create_form(s) else { return };
    let req = CreateServer {
        name: f.name.text.trim().to_string(),
        kind: f.kind,
        version: f.version.clone(),
        loader: f.kind.has_loader_versions().then(|| f.loader.clone()),
        memory_mb: Some(f.memory_mb),
        port: f.port.text.trim().parse().ok(),
        accept_eula: f.eula,
        java: None,
        location: None,
    };
    f.creating = true;
    f.error = None;
    let k = s.knife.clone();
    s.spawn_with(async move { k.create_server(req) }, |s, r| match r {
        Ok((id, task)) => {
            s.dialog = None;
            s.when_done(task, move |s, t| {
                if t.state == TaskState::Completed {
                    s.select(id);
                    s.set_tab(crate::app::Tab::Console);
                }
            });
        }
        Err(e) => {
            if let Some(f) = create_form(s) {
                f.creating = false;
                f.error = Some(e.to_string());
            }
        }
    });
}

fn create_view(s: &State, u: &Ui, layer: &mut Vec<El>, f: &CreateForm) {
    let info = s.kind_info(f.kind);
    let mut b = col().w_full().gap(4.0);
    b = b.child(ui::setting(u, "Type", info.map(|i| i.description), kind_select(s, u, layer, "create-kind", f.kind, true, set_kind)));
    let versions = match &f.versions {
        None => ui::muted(u, "Loading versions..."),
        Some(v) if v.is_empty() => ui::muted(u, "No versions found"),
        Some(v) => {
            let o: Vec<(String, String)> = v.iter().map(|x| (x.id.clone(), if x.stable { x.id.clone() } else { format!("{} (snapshot)", x.id) })).collect();
            ui::select(u, s, layer, "create-version", &o, Some(&f.version), 200.0, |s, v| {
                if let Some(f) = create_form(s) {
                    f.version = v.to_string();
                }
                suggest_name(s);
                load_create_loaders(s);
            })
        }
    };
    b = b.child(ui::setting(u, "Minecraft version", None, versions));
    if f.kind.has_loader_versions() {
        let o: Vec<(String, String)> = f.loaders.iter().map(|l| (l.id.clone(), format!("{}{}", l.id, if l.recommended { " (recommended)" } else if !l.stable { " (beta)" } else { "" }))).collect();
        b = b.child(ui::setting(
            u,
            "Loader version",
            None,
            if o.is_empty() {
                ui::muted(u, "Loading...")
            } else {
                ui::select(u, s, layer, "create-loader", &o, Some(&f.loader), 200.0, |s, v| {
                    if let Some(f) = create_form(s) {
                        f.loader = v.to_string()
                    }
                })
            },
        ));
    }
    let taken = s.servers.iter().any(|x| x.name.eq_ignore_ascii_case(f.name.text.trim()));
    b = b.child(ui::setting(
        u,
        "Name",
        taken.then_some("A server with this name already exists."),
        ui::input(u, "create-name", &f.name, "Server name", |s| create_form(s).map(|f| &mut f.name)).w(240.0),
    ));
    b = b.child(ui::setting(
        u,
        "Memory",
        None,
        ui::select(u, s, layer, "create-memory", &memory_options(s), Some(&f.memory_mb.to_string()), 140.0, |s, v| {
            if let (Some(f), Ok(m)) = (create_form(s), v.parse()) {
                f.memory_mb = m
            }
        }),
    ));
    b = b.child(ui::setting(u, "Port", None, ui::input(u, "create-port", &f.port, "25565", |s| create_form(s).map(|f| &mut f.port)).w(110.0)));
    if !f.kind.is_proxy() {
        let on = f.eula;
        b = b.child(
            row()
                .w_full()
                .pt(6.0)
                .gap(8.0)
                .center_y()
                .child(ui::checkbox(u, "create-eula", on, "I agree to the Minecraft EULA", move |s| {
                    if let Some(f) = create_form(s) {
                        f.eula = !on
                    }
                }))
                .child(ui::small_button_tx(u, "create-eula-read", "Read it", Kind::Ghost, true, |s, tx| open_url(s, tx, "https://aka.ms/MinecraftEULA"))),
        );
    }
    if let Some(e) = &f.error {
        b = b.child(ui::note(u, u.p.err, e.clone()));
    }
    let footer = row()
        .gap(8.0)
        .child(ui::small_button(u, "to-modpack", "Import a modpack instead", Kind::Ghost, true, open_modpack))
        .child(el().grow(1.0))
        .child(ui::button(u, "create-cancel", "Cancel", Kind::Ghost, true, |s| s.dialog = None))
        .child(ui::button(u, "create-ok", if f.creating { "Creating..." } else { "Create server" }, Kind::Primary, can_create(s, f), create));
    ui::dialog("create-dialog", "New server").width(560.0).open(true).on_close(|s: &mut State| s.dialog = None).child(b).footer(footer).build(&u.k, layer);
}

pub fn open_url(s: &mut State, tx: &mut Tx, url: &str) {
    if let Err(e) = tx.open_url(url) {
        s.fail(&knife_core::Error::other(e.to_string()))
    }
}

// ---- modpack --------------------------------------------------------------------------

pub struct ModpackForm {
    pub pack: Option<ModpackPreview>,
    pub loading: bool,
    pub error: Option<String>,
    pub name: TextEdit,
    pub port: TextEdit,
    pub memory_mb: u32,
    pub java: String,
    pub runtimes: Vec<JavaRuntime>,
    pub location: PathBuf,
    pub eula: bool,
    pub excluded: Vec<String>,
    pub all_files: bool,
    pub task: Option<Uuid>,
    pub server: Option<ServerId>,
}

fn modpack_form(s: &mut State) -> Option<&mut ModpackForm> {
    match &mut s.dialog {
        Some(Dialog::Modpack(f)) => Some(f),
        _ => None,
    }
}

pub fn open_modpack(s: &mut State) {
    s.open = None;
    s.dialog = Some(Dialog::Modpack(Box::new(ModpackForm {
        pack: None,
        loading: false,
        error: None,
        name: TextEdit::new(""),
        port: TextEdit::new(""),
        memory_mb: 4096,
        java: "auto".into(),
        runtimes: Vec::new(),
        location: s.settings.servers_dir.clone(),
        eula: false,
        excluded: Vec::new(),
        all_files: false,
        task: None,
        server: None,
    })));
    let k = s.knife.clone();
    s.spawn(async move { Ok(k.java_runtimes(false).await) }, |s, r| {
        if let Some(f) = modpack_form(s) {
            f.runtimes = r
        }
    });
}

fn needs_attention(f: &knife_core::modpack::PackFile) -> bool {
    matches!(f.server, ServerSupport::Unknown | ServerSupport::Optional) || f.client_only_on_modrinth || !f.included
}

fn file_on(form: &ModpackForm, f: &knife_core::modpack::PackFile) -> bool {
    f.problem.is_none() && f.server != ServerSupport::Unsupported && !form.excluded.contains(&f.path)
}

fn load_pack(s: &mut State, path: PathBuf) {
    if let Some(f) = modpack_form(s) {
        f.loading = true;
        f.error = None;
        f.pack = None;
    }
    let default_mb = s.settings.default_memory_mb;
    let max = max_mb(s);
    let k = s.knife.clone();
    s.spawn_with(async move { k.inspect_modpack(path).await }, move |s, r| match r {
        Ok(p) => {
            let name = unique_name(s, &p.info.name);
            let port = s.knife.next_free_port(p.info.kind.default_port());
            let Some(f) = modpack_form(s) else { return };
            f.loading = false;
            f.name = TextEdit::new(&name);
            f.port = TextEdit::new(port.to_string());
            f.excluded = p.info.files.iter().filter(|x| !x.included && x.problem.is_none() && x.server != ServerSupport::Unsupported).map(|x| x.path.clone()).collect();
            f.all_files = !p.info.files.iter().any(needs_attention);
            let wanted = if p.info.kind == ServerKind::Vanilla { default_mb } else { default_mb.max(6144) };
            f.memory_mb = wanted.min(max);
            f.pack = Some(p);
        }
        Err(e) => {
            if let Some(f) = modpack_form(s) {
                f.loading = false;
                f.error = Some(e.to_string());
            }
        }
    });
}

fn install_pack(s: &mut State) {
    let servers_dir = s.settings.servers_dir.clone();
    let Some(f) = modpack_form(s) else { return };
    let Some(pack) = &f.pack else { return };
    let req = CreateFromModpack {
        path: pack.info.path.clone(),
        name: f.name.text.trim().to_string(),
        memory_mb: Some(f.memory_mb),
        port: f.port.text.trim().parse().ok(),
        accept_eula: f.eula,
        java: (f.java != "auto").then(|| JavaChoice::Custom { path: PathBuf::from(&f.java) }),
        location: (f.location != servers_dir).then(|| f.location.clone()),
        excluded: f.excluded.clone(),
    };
    f.error = None;
    let k = s.knife.clone();
    s.spawn_with(crate::app::blocking(move || k.create_from_modpack(req)), |s, r| match r {
        Ok((id, task)) => {
            if let Some(f) = modpack_form(s) {
                f.task = Some(task);
                f.server = Some(id);
            }
            s.when_done(task, move |s, t| {
                if t.state == TaskState::Completed {
                    if matches!(s.dialog, Some(Dialog::Modpack(_))) {
                        s.dialog = None;
                    }
                    s.select(id);
                    s.set_tab(crate::app::Tab::Console);
                    s.success("Modpack installed");
                }
            });
        }
        Err(e) => {
            if let Some(f) = modpack_form(s) {
                f.error = Some(e.to_string())
            }
        }
    });
}

fn modpack_view(s: &State, u: &Ui, layer: &mut Vec<El>, f: &ModpackForm) {
    let task = f.task.and_then(|id| s.tasks.iter().find(|t| t.id == id));
    let mut b = col().w_full().gap(6.0);
    let mut footer = row().gap(8.0).child(el().grow(1.0));

    if let Some(t) = task {
        b = b.child(ui::strong(u, t.title.clone()));
        match t.state {
            TaskState::Running => {
                b = b.child(ui::muted(u, t.stage.clone())).child(ui::progress(u, t.progress)).child(ui::muted(u, "You can close this window; installation continues in the background."));
                let id = t.id;
                footer = footer
                    .child(ui::button(u, "modpack-hide", "Close", Kind::Ghost, true, |s| s.dialog = None))
                    .child(ui::button(u, "modpack-cancel-task", "Cancel install", Kind::Danger, t.cancellable, move |s| {
                        s.knife.cancel_task(id);
                    }));
            }
            TaskState::Failed | TaskState::Cancelled => {
                let msg = if t.state == TaskState::Cancelled {
                    "Installation cancelled. Downloaded files were removed.".to_string()
                } else {
                    format!("{} Nothing was left behind. You can change the settings and try again.", t.error.as_ref().map(|e| e.message.clone()).unwrap_or_default())
                };
                b = b.child(ui::note(u, u.p.err, msg));
                let id = t.id;
                footer = footer.child(ui::button(u, "modpack-back", "Back", Kind::Normal, true, move |s| {
                    s.dismiss_task(id);
                    if let Some(f) = modpack_form(s) {
                        f.task = None;
                        f.server = None;
                    }
                }));
            }
            TaskState::Completed => b = b.child(ui::muted(u, "Done")),
        }
        ui::dialog("modpack-dialog", "Import modpack").width(600.0).open(true).on_close(|s: &mut State| s.dialog = None).child(b).footer(footer).build(&u.k, layer);
        return;
    }

    match &f.pack {
        None => {
            b = b
                .child(ui::muted(u, "Knife sets up a dedicated server with the pack's server-side mods and files. Choose a Modrinth modpack (.mrpack)."))
                .child(row().w_full().py(16.0).center().child(ui::button_tx(u, "modpack-pick", if f.loading { "Reading..." } else { "Choose .mrpack file" }, Kind::Primary, !f.loading, |_, tx| {
                    tx.open_file(FileDialogOptions { title: "Choose a modpack".into(), filters: vec![("Modrinth modpack".into(), vec!["mrpack".into()])], ..Default::default() }, |s: &mut State, r, _| {
                        if let Ok(Some(p)) = r {
                            load_pack(s, p)
                        }
                    });
                })));
        }
        Some(p) => {
            let info = &p.info;
            b = b.child(
                row()
                    .w_full()
                    .gap(8.0)
                    .center_y()
                    .child(
                        col()
                            .grow(1.0)
                            .shrink()
                            .gap(2.0)
                            .child(ui::strong(u, format!("{} {}", info.name, info.version_id)))
                            .child(ui::muted(u, format!("Minecraft {} · {}{}", info.minecraft, info.kind.name(), info.loader.as_ref().map(|l| format!(" {l}")).unwrap_or_default()))),
                    )
                    .child(ui::small_button(u, "modpack-change", "Change", Kind::Ghost, true, |s| {
                        if let Some(f) = modpack_form(s) {
                            f.pack = None
                        }
                    })),
            );
            if let Some(sum) = &info.summary {
                b = b.child(ui::muted(u, sum.clone()));
            }
            for w in &info.warnings {
                b = b.child(ui::note(u, u.p.warn, w.clone()));
            }
            let taken = s.servers.iter().any(|x| x.name.eq_ignore_ascii_case(f.name.text.trim()));
            b = b
                .child(ui::setting(u, "Server name", taken.then_some("A server with this name already exists."), ui::input(u, "modpack-name", &f.name, "Name", |s| modpack_form(s).map(|f| &mut f.name)).w(240.0)))
                .child(ui::setting(u, "Port", None, ui::input(u, "modpack-port", &f.port, "25565", |s| modpack_form(s).map(|f| &mut f.port)).w(110.0)));
            let req = &p.java_requirement;
            let mut java = vec![("auto".to_string(), format!("Automatic (Java {}+)", req.min))];
            for r in f.runtimes.iter().filter(|r| r.major >= req.min && req.max.is_none_or(|m| r.major <= m)) {
                java.push((r.path.display().to_string(), format!("Java {}", r.version)));
            }
            b = b
                .child(ui::setting(
                    u,
                    "Java",
                    None,
                    ui::select(u, s, layer, "modpack-java", &java, Some(&f.java), 220.0, |s, v| {
                        if let Some(f) = modpack_form(s) {
                            f.java = v.to_string()
                        }
                    }),
                ))
                .child(ui::setting(
                    u,
                    "Memory",
                    None,
                    ui::select(u, s, layer, "modpack-memory", &memory_options(s), Some(&f.memory_mb.to_string()), 140.0, |s, v| {
                        if let (Some(f), Ok(m)) = (modpack_form(s), v.parse()) {
                            f.memory_mb = m
                        }
                    }),
                ))
                .child(ui::setting(
                    u,
                    "Location",
                    Some(&f.location.display().to_string()),
                    ui::small_button_tx(u, "modpack-location", "Change", Kind::Normal, true, |_, tx| {
                        tx.open_folder(FileDialogOptions { title: "Where to create the server".into(), ..Default::default() }, |s: &mut State, r, _| {
                            if let (Ok(Some(p)), Some(f)) = (r, modpack_form(s)) {
                                f.location = p
                            }
                        });
                    }),
                ));

            // Files.
            let attention: Vec<_> = info.files.iter().filter(|x| needs_attention(x)).collect();
            let chosen: Vec<_> = info.files.iter().filter(|x| file_on(f, x)).collect();
            let download: u64 = chosen.iter().filter(|x| !x.bundled).map(|x| x.size).sum();
            b = b.child(
                row()
                    .w_full()
                    .pt(8.0)
                    .gap(8.0)
                    .center_y()
                    .child(ui::strong(u, format!("{} of {} files · {} to download", chosen.len(), info.files.len(), ui::bytes(download))).grow(1.0).shrink())
                    .child(ui::tabs(
                        u,
                        "modpack-filter",
                        &[format!("Needs a look ({})", attention.len()), "All".to_string()],
                        if f.all_files { 1 } else { 0 },
                        |s, i| {
                            if let Some(f) = modpack_form(s) {
                                f.all_files = i == 1
                            }
                        },
                    )),
            );
            let shown: Vec<_> = if f.all_files { info.files.iter().collect() } else { attention };
            let mut files = col().w_full();
            if shown.is_empty() {
                files = files.child(ui::muted(u, "Nothing needs a look: every file is meant for servers."));
            }
            for (i, pf) in shown.into_iter().enumerate() {
                let on = file_on(f, pf);
                let locked = pf.problem.is_some() || pf.server == ServerSupport::Unsupported;
                let badge = if pf.problem.is_some() {
                    "Unsafe"
                } else if pf.server == ServerSupport::Unsupported {
                    "Client only"
                } else if pf.client_only_on_modrinth {
                    "Client only (Modrinth)"
                } else if pf.server == ServerSupport::Unknown {
                    "Unknown"
                } else if pf.server == ServerSupport::Optional {
                    "Optional"
                } else if pf.bundled {
                    "Bundled"
                } else {
                    ""
                };
                let name = pf.title.clone().unwrap_or_else(|| pf.path.rsplit('/').next().unwrap_or(&pf.path).to_string());
                let path = pf.path.clone();
                let mut r = row().key(format!("pack-file-{i}")).w_full().py(3.0).gap(8.0).center_y();
                r = if locked {
                    r.child(ui::label(u, name).color(u.p.muted).grow(1.0).shrink().max_lines(1))
                } else {
                    r.child(
                        ui::checkbox(u, format!("pack-file-{i}-on"), on, &name, move |s| {
                            if let Some(f) = modpack_form(s) {
                                if let Some(pos) = f.excluded.iter().position(|x| *x == path) {
                                    f.excluded.remove(pos);
                                } else {
                                    f.excluded.push(path.clone());
                                }
                            }
                        })
                        .grow(1.0)
                        .shrink(),
                    )
                };
                if let Some(problem) = &pf.problem {
                    r = r.child(ui::muted(u, problem.clone()).color(u.p.err).max_lines(1));
                }
                r = r.child(ui::muted(u, badge.to_string())).child(ui::muted(u, ui::bytes(pf.size)).w(70.0));
                files = files.child(r);
            }
            b = b.child(files.scroll(ScrollSpec { stick_bottom: false }).w_full().max_h(220.0));
            let on = f.eula;
            b = b.child(
                row()
                    .w_full()
                    .pt(6.0)
                    .gap(8.0)
                    .center_y()
                    .child(ui::checkbox(u, "modpack-eula", on, "I agree to the Minecraft EULA", move |s| {
                        if let Some(f) = modpack_form(s) {
                            f.eula = !on
                        }
                    }))
                    .child(ui::small_button_tx(u, "modpack-eula-read", "Read it", Kind::Ghost, true, |s, tx| open_url(s, tx, "https://aka.ms/MinecraftEULA"))),
            );
            let ready = !f.name.text.trim().is_empty() && !taken && f.eula;
            footer = footer.child(ui::button(u, "modpack-cancel", "Cancel", Kind::Ghost, true, |s| s.dialog = None)).child(ui::button(u, "modpack-install", "Install", Kind::Primary, ready, install_pack));
        }
    }
    if f.pack.is_none() {
        footer = footer.child(ui::button(u, "modpack-cancel", "Cancel", Kind::Ghost, true, |s| s.dialog = None));
    }
    if let Some(e) = &f.error {
        b = b.child(ui::note(u, u.p.err, e.clone()));
    }
    ui::dialog("modpack-dialog", "Import modpack").width(640.0).open(true).on_close(|s: &mut State| s.dialog = None).child(b).footer(footer).build(&u.k, layer);
}

// ---- import existing ----------------------------------------------------------------

pub struct ForkInfo {
    pub data_dir: Option<PathBuf>,
    pub entries: Vec<ForkEntry>,
    pub fork2: bool,
}

pub struct ImportForm {
    pub fork_mode: bool,
    pub detected: Option<Detected>,
    pub detecting: bool,
    pub name: TextEdit,
    pub kind: ServerKind,
    pub version: TextEdit,
    pub install_software: bool,
    pub importing: bool,
    pub error: Option<String>,
    pub fork: Option<ForkInfo>,
    pub chosen: Vec<String>,
}

fn import_form(s: &mut State) -> Option<&mut ImportForm> {
    match &mut s.dialog {
        Some(Dialog::Import(f)) => Some(f),
        _ => None,
    }
}

pub fn open_import(s: &mut State) {
    s.open = None;
    s.dialog = Some(Dialog::Import(Box::new(ImportForm {
        fork_mode: false,
        detected: None,
        detecting: false,
        name: TextEdit::new(""),
        kind: ServerKind::Vanilla,
        version: TextEdit::new(""),
        install_software: false,
        importing: false,
        error: None,
        fork: None,
        chosen: Vec::new(),
    })));
}

fn same_path(a: &std::path::Path, b: &std::path::Path) -> bool {
    let n = |p: &std::path::Path| p.to_string_lossy().trim_end_matches(['/', '\\']).to_lowercase();
    n(a) == n(b)
}

fn detect(s: &mut State, dir: PathBuf) {
    if let Some(f) = import_form(s) {
        f.detecting = true;
        f.error = None;
    }
    let k = s.knife.clone();
    s.spawn_with(async move { k.detect_directory(dir).await }, |s, r| {
        let Some(f) = import_form(s) else { return };
        f.detecting = false;
        match r {
            Ok(d) => {
                f.name = TextEdit::new(&d.name);
                f.kind = d.kind.unwrap_or(ServerKind::Vanilla);
                f.version = TextEdit::new(d.version.as_deref().unwrap_or(""));
                f.install_software = d.launch.is_none();
                f.detected = Some(d);
            }
            Err(e) => f.error = Some(e.to_string()),
        }
    });
}

fn load_fork(s: &mut State) {
    let servers: Vec<PathBuf> = s.servers.iter().map(|x| x.path.clone()).collect();
    s.call(
        |k| {
            let found = k.fork_installation()?;
            Ok(ForkInfo { data_dir: found.as_ref().map(|f| f.0.clone()), entries: found.map(|f| f.1).unwrap_or_default(), fork2: knife_core::import::fork2_database().is_some() })
        },
        move |s, info| {
            if let Some(f) = import_form(s) {
                f.chosen = info.entries.iter().filter(|e| e.exists && !e.is_network && e.kind.is_some() && !servers.iter().any(|p| same_path(p, &e.path))).map(|e| e.name.clone()).collect();
                f.fork = Some(info);
            }
        },
    );
}

fn import_folder(s: &mut State) {
    let Some(f) = import_form(s) else { return };
    let Some(d) = &f.detected else { return };
    let version = f.version.text.trim();
    let req = ImportServer {
        path: d.path.clone(),
        name: f.name.text.trim().to_string(),
        kind: f.kind,
        version: if version.is_empty() { "latest".into() } else { version.to_string() },
        build: d.build.clone(),
        launch: d.launch.clone(),
        install_software: f.install_software || d.launch.is_none(),
        memory_mb: None,
    };
    f.importing = true;
    f.error = None;
    let k = s.knife.clone();
    s.spawn_with(async move { k.import_server(req) }, |s, r| match r {
        Ok((id, task)) => {
            s.dialog = None;
            match task {
                Some(t) => s.when_done(t, move |s, _| s.select(id)),
                None => s.select(id),
            }
        }
        Err(e) => {
            if let Some(f) = import_form(s) {
                f.importing = false;
                f.error = Some(e.to_string());
            }
        }
    });
}

fn import_fork(s: &mut State) {
    let Some(f) = import_form(s) else { return };
    let names = f.chosen.clone();
    f.importing = true;
    s.call(
        move |k| k.import_fork(&names),
        |s, ids| {
            s.dialog = None;
            s.success(format!("Imported {} server{} from Fork", ids.len(), if ids.len() == 1 { "" } else { "s" }));
            if let Some(first) = ids.first() {
                s.select(*first)
            }
        },
    );
}

fn import_view(s: &State, u: &Ui, layer: &mut Vec<El>, f: &ImportForm) {
    let mut b = col().w_full().gap(6.0);
    b = b.child(ui::tabs(u, "import-mode", &["Folder".to_string(), "From Fork".to_string()], if f.fork_mode { 1 } else { 0 }, |s, i| {
        if let Some(f) = import_form(s) {
            f.fork_mode = i == 1;
        }
        if i == 1 && import_form(s).is_some_and(|f| f.fork.is_none()) {
            load_fork(s)
        }
    }));
    let mut footer = row().gap(8.0).child(el().grow(1.0)).child(ui::button(u, "import-cancel", "Cancel", Kind::Ghost, true, |s| s.dialog = None));
    if !f.fork_mode {
        b = b.child(ui::muted(u, "Files stay where they are. Knife only adds what it needs to run the server."));
        let pick = ui::small_button_tx(u, "import-pick", if f.detecting { "Reading..." } else if f.detected.is_some() { "Change" } else { "Choose folder" }, Kind::Normal, !f.detecting, |_, tx| {
            tx.open_folder(FileDialogOptions { title: "Select a server folder".into(), ..Default::default() }, |s: &mut State, r, _| {
                if let Ok(Some(p)) = r {
                    detect(s, p)
                }
            });
        });
        match &f.detected {
            None => b = b.child(row().w_full().py(14.0).center().child(pick)),
            Some(d) => {
                b = b.child(row().w_full().gap(8.0).center_y().child(ui::label(u, d.path.display().to_string()).grow(1.0).shrink().max_lines(1)).child(pick));
                let registered = s.servers.iter().any(|x| same_path(&x.path, &d.path));
                if registered {
                    b = b.child(ui::note(u, u.p.warn, "This folder is already registered in Knife."));
                } else if !d.looks_like_server {
                    b = b.child(ui::note(u, u.p.warn, "This folder does not look like a Minecraft server. Knife can install server software into it."));
                }
                b = b
                    .child(ui::setting(u, "Name", None, ui::input(u, "import-name", &f.name, "Name", |s| import_form(s).map(|f| &mut f.name)).w(240.0)))
                    .child(ui::setting(u, "Type", None, kind_select(s, u, layer, "import-kind", f.kind, true, |s, k| {
                        if let Some(f) = import_form(s) {
                            f.kind = k
                        }
                    })))
                    .child(ui::setting(u, "Minecraft version", Some("Empty means the latest."), ui::input(u, "import-version", &f.version, "latest", |s| import_form(s).map(|f| &mut f.version)).w(140.0)));
                if d.launch.is_some() {
                    let on = f.install_software;
                    b = b.child(ui::checkbox(u, "import-install", on, "Download fresh server software (keeps worlds and settings)", move |s| {
                        if let Some(f) = import_form(s) {
                            f.install_software = !on
                        }
                    }));
                } else {
                    b = b.child(ui::muted(u, "No server jar was found, so Knife downloads the server software."));
                }
                let ready = !f.importing && !registered && !f.name.text.trim().is_empty();
                footer = footer.child(ui::button(u, "import-ok", if f.importing { "Importing..." } else { "Import" }, Kind::Primary, ready, import_folder));
            }
        }
    } else {
        match &f.fork {
            None => b = b.child(ui::muted(u, "Looking for Fork...")),
            Some(info) if info.data_dir.is_none() => {
                b = b.child(ui::note(u, u.p.muted, "No Fork installation was found on this computer."));
                if info.fork2 {
                    b = b.child(ui::muted(u, "Fork 2 keeps its servers in a database Knife cannot read yet. Import their folders one by one instead."));
                }
            }
            Some(info) => {
                b = b.child(ui::muted(u, "Servers are imported in place. Fork's memory, Java, startup and schedule settings are carried over."));
                let mut list = col().w_full().gap(2.0);
                for (i, e) in info.entries.iter().enumerate() {
                    let registered = s.servers.iter().any(|x| same_path(&x.path, &e.path));
                    let why = if !e.exists {
                        Some("Folder missing")
                    } else if e.is_network {
                        Some("Networks are not imported")
                    } else if e.kind.is_none() {
                        Some("Unknown type")
                    } else if registered {
                        Some("Already in Knife")
                    } else {
                        None
                    };
                    let on = f.chosen.contains(&e.name);
                    let desc = format!("{} {}", e.kind.map(|k| k.name()).unwrap_or("?"), e.version.clone().unwrap_or_default());
                    let name = e.name.clone();
                    let r = match why {
                        Some(w) => row().w_full().py(4.0).gap(8.0).child(ui::label(u, e.name.clone()).color(u.p.muted).grow(1.0)).child(ui::muted(u, w.to_string())),
                        None => row()
                            .w_full()
                            .py(4.0)
                            .gap(8.0)
                            .center_y()
                            .child(
                                ui::checkbox(u, format!("fork-{i}"), on, &e.name, move |s| {
                                    if let Some(f) = import_form(s) {
                                        if let Some(p) = f.chosen.iter().position(|x| *x == name) {
                                            f.chosen.remove(p);
                                        } else {
                                            f.chosen.push(name.clone());
                                        }
                                    }
                                })
                                .grow(1.0),
                            )
                            .child(ui::muted(u, desc)),
                    };
                    list = list.child(r);
                }
                b = b.child(list.scroll(ScrollSpec { stick_bottom: false }).w_full().max_h(300.0));
                footer = footer.child(ui::button(u, "fork-import", if f.importing { "Importing..." } else { "Import" }, Kind::Primary, !f.importing && !f.chosen.is_empty(), import_fork));
            }
        }
    }
    if let Some(e) = &f.error {
        b = b.child(ui::note(u, u.p.err, e.clone()));
    }
    ui::dialog("import-dialog", "Import existing server").width(560.0).open(true).on_close(|s: &mut State| s.dialog = None).child(b).footer(footer).build(&u.k, layer);
}

// ---- app settings ---------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SettingsPage {
    General,
    Java,
    About,
}

pub struct AppSettingsForm {
    pub page: SettingsPage,
    pub runtimes: Option<Vec<JavaRuntime>>,
    pub scanning: bool,
    pub download_major: String,
    pub stop_timeout: TextEdit,
    pub console_history: TextEdit,
}

fn settings_form(s: &mut State) -> Option<&mut AppSettingsForm> {
    match &mut s.dialog {
        Some(Dialog::Settings(f)) => Some(f),
        _ => None,
    }
}

pub fn open_settings(s: &mut State) {
    s.open = None;
    s.dialog = Some(Dialog::Settings(Box::new(AppSettingsForm {
        page: SettingsPage::General,
        runtimes: None,
        scanning: false,
        download_major: "21".into(),
        stop_timeout: TextEdit::new(s.settings.stop_timeout_secs.to_string()),
        console_history: TextEdit::new(s.settings.console_history.to_string()),
    })));
}

fn scan_java(s: &mut State, refresh: bool) {
    if let Some(f) = settings_form(s) {
        f.scanning = true
    }
    let k = s.knife.clone();
    s.spawn(async move { Ok(k.java_runtimes(refresh).await) }, |s, r| {
        if let Some(f) = settings_form(s) {
            f.scanning = false;
            f.runtimes = Some(r);
        }
    });
}

fn save_numbers(s: &mut State) {
    let Some(f) = settings_form(s) else { return };
    let (timeout, history) = (f.stop_timeout.text.trim().parse::<u64>().ok(), f.console_history.text.trim().parse::<usize>().ok());
    let mut next = s.settings.clone();
    if let Some(t) = timeout.filter(|t| (5..=3600).contains(t)) {
        next.stop_timeout_secs = t;
    }
    if let Some(h) = history.filter(|h| (100..=100_000).contains(h)) {
        next.console_history = h;
    }
    s.save_settings(next);
}

fn app_settings_view(s: &State, u: &Ui, layer: &mut Vec<El>, f: &AppSettingsForm) {
    let st = &s.settings;
    let pages = [SettingsPage::General, SettingsPage::Java, SettingsPage::About];
    let tabs = ui::tabs(u, "app-settings-page", &["General".to_string(), "Java".to_string(), "About".to_string()], pages.iter().position(|p| *p == f.page).unwrap_or(0), move |s, i| {
        if let Some(f) = settings_form(s) {
            f.page = pages[i];
        }
        if pages[i] == SettingsPage::Java && settings_form(s).is_some_and(|f| f.runtimes.is_none()) {
            scan_java(s, false)
        }
    });
    // Each page is keyed, so switching pages does not hand one page's rows to another.
    let mut b = col().key(format!("app-settings-{:?}", f.page as u8)).w_full().gap(4.0);
    match f.page {
        SettingsPage::General => {
            let theme = match st.theme {
                Theme::System => "system",
                Theme::Dark => "dark",
                Theme::Light => "light",
            };
            b = b.child(ui::setting(
                u,
                "Theme",
                None,
                ui::select(u, s, layer, "theme", &ui::opts([("system", "System"), ("dark", "Dark"), ("light", "Light")]), Some(theme), 140.0, |s, v| {
                    let mut next = s.settings.clone();
                    next.theme = match v {
                        "dark" => Theme::Dark,
                        "light" => Theme::Light,
                        _ => Theme::System,
                    };
                    s.save_settings(next)
                }),
            ));
            b = b.child(ui::setting(
                u,
                "Servers folder",
                Some(&format!("{}\nWhere new servers are created. Existing servers stay where they are.", st.servers_dir.display())),
                ui::small_button_tx(u, "servers-dir", "Change", Kind::Normal, true, |_, tx| {
                    tx.open_folder(FileDialogOptions { title: "Servers folder".into(), ..Default::default() }, |s: &mut State, r, _| {
                        if let Ok(Some(p)) = r {
                            let mut next = s.settings.clone();
                            next.servers_dir = p;
                            s.save_settings(next)
                        }
                    });
                }),
            ));
            let backups = if st.backups_dir.as_os_str().is_empty() { s.knife.backups_root() } else { st.backups_dir.clone() };
            let mut bc = row().gap(6.0).center_y();
            if !st.backups_dir.as_os_str().is_empty() {
                bc = bc.child(ui::small_button(u, "backups-dir-reset", "Reset", Kind::Ghost, true, |s| {
                    let mut next = s.settings.clone();
                    next.backups_dir = PathBuf::new();
                    s.save_settings(next)
                }));
            }
            bc = bc.child(ui::small_button_tx(u, "backups-dir", "Change", Kind::Normal, true, |_, tx| {
                tx.open_folder(FileDialogOptions { title: "Backups folder".into(), ..Default::default() }, |s: &mut State, r, _| {
                    if let Ok(Some(p)) = r {
                        let mut next = s.settings.clone();
                        next.backups_dir = p;
                        s.save_settings(next)
                    }
                });
            }));
            b = b.child(ui::setting(u, "Backups folder", Some(&format!("{}\nWhere backups are stored. Backups already taken are not moved.", backups.display())), bc));
            b = b.child(ui::setting(
                u,
                "Default memory for new servers",
                None,
                ui::select(u, s, layer, "default-memory", &memory_options(s), Some(&st.default_memory_mb.to_string()), 140.0, |s, v| {
                    if let Ok(m) = v.parse() {
                        let mut next = s.settings.clone();
                        next.default_memory_mb = m;
                        s.save_settings(next)
                    }
                }),
            ));
            let numbers_changed = f.stop_timeout.text.trim() != st.stop_timeout_secs.to_string() || f.console_history.text.trim() != st.console_history.to_string();
            b = b
                .child(ui::setting(
                    u,
                    "Graceful stop timeout",
                    Some("Seconds to wait for a server to save and stop before it is forced to close."),
                    ui::input_submit(u, "stop-timeout", &f.stop_timeout, "90", |s| settings_form(s).map(|f| &mut f.stop_timeout), save_numbers).w(90.0),
                ))
                .child(ui::setting(
                    u,
                    "Console history",
                    Some("Lines kept per server in the console."),
                    ui::input_submit(u, "console-history", &f.console_history, "5000", |s| settings_form(s).map(|f| &mut f.console_history), save_numbers).w(90.0),
                ));
            if numbers_changed {
                b = b.child(row().w_full().child(el().grow(1.0)).child(ui::small_button(u, "numbers-save", "Save", Kind::Primary, true, save_numbers)));
            }
            let (snap, upd) = (st.show_snapshots, st.check_for_updates);
            b = b
                .child(ui::setting(
                    u,
                    "Show snapshots and pre-releases",
                    None,
                    ui::switch(u, "show-snapshots", snap, "Show snapshots", move |s| {
                        let mut next = s.settings.clone();
                        next.show_snapshots = !snap;
                        s.save_settings(next)
                    }),
                ))
                .child(ui::setting(
                    u,
                    "Check for new Knife versions on launch",
                    Some("Asks GitHub for the latest release. Knife never downloads or installs updates by itself."),
                    ui::switch(u, "check-updates-launch", upd, "Check for new versions", move |s| {
                        let mut next = s.settings.clone();
                        next.check_for_updates = !upd;
                        s.save_settings(next)
                    }),
                ));
        }
        SettingsPage::Java => {
            let auto = st.auto_download_java;
            b = b.child(ui::setting(
                u,
                "Download Java automatically",
                Some("Knife installs a compatible Eclipse Temurin runtime when a server needs one."),
                ui::switch(u, "auto-java", auto, "Download Java automatically", move |s| {
                    let mut next = s.settings.clone();
                    next.auto_download_java = !auto;
                    s.save_settings(next)
                }),
            ));
            b = b.child(
                row()
                    .w_full()
                    .pt(8.0)
                    .gap(8.0)
                    .center_y()
                    .child(ui::strong(u, "Installed runtimes").grow(1.0))
                    .child(ui::small_button(u, "java-scan", if f.scanning { "Scanning..." } else { "Scan again" }, Kind::Ghost, !f.scanning, |s| scan_java(s, true))),
            );
            match &f.runtimes {
                None => b = b.child(ui::muted(u, "Scanning...")),
                Some(list) if list.is_empty() => b = b.child(ui::muted(u, "No Java runtimes found")),
                Some(list) => {
                    for (i, r) in list.iter().enumerate() {
                        let path = r.path.clone();
                        let major = r.major;
                        let mut line = row()
                            .key(format!("java-{i}"))
                            .w_full()
                            .py(5.0)
                            .gap(10.0)
                            .center_y()
                            .child(col().grow(1.0).shrink().gap(1.0).child(ui::label(u, format!("Java {} ({})", r.major, r.version))).child(ui::muted(u, format!("{}{}", r.path.display(), if r.managed { " · installed by Knife" } else { "" }))));
                        if r.managed {
                            line = line.child(ui::small_button(u, format!("java-{i}-remove"), "Remove", Kind::Ghost, true, move |s| {
                                let path = path.clone();
                                s.ask(
                                    crate::app::Confirm::new(format!("Remove Java {major}?"), "Servers that need it will download it again when they start.", "Remove", move |s, _| {
                                        let k = s.knife.clone();
                                        s.spawn(async move { k.remove_java(&path).await }, |s, _| scan_java(s, true))
                                    })
                                    .danger(),
                                )
                            }));
                        }
                        b = b.child(line);
                    }
                }
            }
            let majors = ui::opts([("25", "Java 25"), ("21", "Java 21"), ("17", "Java 17"), ("11", "Java 11"), ("8", "Java 8")]);
            b = b.child(
                row()
                    .w_full()
                    .pt(10.0)
                    .gap(8.0)
                    .center_y()
                    .child(el().grow(1.0))
                    .child(ui::select(u, s, layer, "java-major", &majors, Some(&f.download_major), 120.0, |s, v| {
                        if let Some(f) = settings_form(s) {
                            f.download_major = v.to_string()
                        }
                    }))
                    .child(ui::small_button(u, "java-download", "Download Temurin", Kind::Normal, true, |s| {
                        let Some(major) = settings_form(s).and_then(|f| f.download_major.parse::<u32>().ok()) else { return };
                        let task = s.knife.download_java(major);
                        s.when_done(task, |s, t| {
                            if t.state == TaskState::Completed {
                                scan_java(s, true)
                            }
                        });
                    })),
            );
        }
        SettingsPage::About => {
            let mut c = row().gap(8.0).center_y();
            if let Some(up) = &s.update {
                let url = up.url.clone();
                c = c.child(ui::small_button_tx(u, "download-update", &format!("Download {}", up.version), Kind::Primary, true, move |s, tx| open_url(s, tx, &url)));
            }
            c = c.child(ui::small_button(u, "check-now", "Check for updates", Kind::Normal, true, |s| s.check_update(false)));
            let (data, logs) = (s.info.data_dir.clone(), s.info.log_dir.clone());
            b = b
                .child(ui::setting(u, &format!("Knife {}", s.info.version), Some("Native frontend (experimental)"), c))
                .child(ui::setting(u, "Data folder", Some(&s.info.data_dir.display().to_string()), ui::small_button_tx(u, "open-data", "Open", Kind::Normal, true, move |s, tx| ui::open_path(s, tx, &data))))
                .child(ui::setting(u, "Logs", Some(&s.info.log_dir.display().to_string()), ui::small_button_tx(u, "open-logs", "Open", Kind::Normal, true, move |s, tx| {
                    let _ = std::fs::create_dir_all(&logs);
                    ui::open_path(s, tx, &logs)
                })));
        }
    }
    let b = col().w_full().gap(4.0).child(tabs).child(b);
    let footer = row().gap(8.0).child(el().grow(1.0)).child(ui::button(u, "settings-done", "Done", Kind::Primary, true, |s| {
        save_numbers(s);
        s.dialog = None
    }));
    ui::dialog("app-settings", "Settings").width(620.0).open(true).on_close(|s: &mut State| s.dialog = None).child(b).footer(footer).build(&u.k, layer);
}

// ---- EULA, quit, confirm ----------------------------------------------------------------

fn eula_view(s: &State, u: &Ui, layer: &mut Vec<El>, id: ServerId) {
    let name = s.server_by(id).map(|x| x.name.clone()).unwrap_or_else(|| "this server".into());
    let b = col()
        .w_full()
        .gap(10.0)
        .child(ui::label(u, format!("Before {name} can start, you need to agree to the Minecraft End User License Agreement. Knife records your acceptance in the server's eula.txt.")))
        .child(row().child(ui::small_button_tx(u, "eula-read", "Read the EULA", Kind::Ghost, true, |s, tx| open_url(s, tx, "https://aka.ms/MinecraftEULA"))));
    let footer = row()
        .gap(8.0)
        .child(el().grow(1.0))
        .child(ui::button(u, "eula-cancel", "Cancel", Kind::Ghost, true, |s| s.eula_for = None))
        .child(ui::button(u, "eula-accept", "I agree, start server", Kind::Primary, true, move |s| {
            s.eula_for = None;
            s.call(move |k| k.accept_eula(id), move |s, _| s.start(id));
        }));
    ui::dialog("eula", "Minecraft EULA").width(460.0).open(true).on_close(|s: &mut State| s.eula_for = None).child(b).footer(footer).build(&u.k, layer);
}

/// Stop every server, then quit.
pub fn stop_and_quit(s: &mut State) {
    s.quitting = true;
    let k = s.knife.clone();
    match s.handle.clone() {
        Some(h) => {
            s.rt.spawn(async move {
                k.stop_all().await;
                h.update(|_, tx| tx.quit());
            });
        }
        None => s.rt.block_on(k.stop_all()),
    }
}

fn quit_view(s: &State, u: &Ui, layer: &mut Vec<El>) {
    let running: Vec<&str> = s.servers.iter().filter(|x| s.status(x.id).is_active()).map(|x| x.name.as_str()).collect();
    let n = running.len();
    let mut b = col().w_full().gap(10.0);
    let mut footer = row().gap(8.0).child(el().grow(1.0));
    if s.quitting {
        b = b.child(ui::label(u, format!("Saving worlds and stopping {n} server{}. Knife closes when they are done.", if n == 1 { "" } else { "s" }))).child(ui::progress(u, None));
    } else {
        b = b.child(ui::label(u, format!("{} {} still running. Quitting stops {} safely first.", running.join(", "), if n == 1 { "is" } else { "are" }, if n == 1 { "it" } else { "them" })));
        footer = footer
            .child(ui::button(u, "quit-cancel", "Cancel", Kind::Ghost, true, |s| s.dialog = None))
            .child(ui::button_tx(u, "quit-minimize", "Minimize", Kind::Normal, true, |s, tx| {
                s.dialog = None;
                tx.minimize();
            }))
            .child(ui::button(u, "quit-stop", "Stop servers and quit", Kind::Danger, true, stop_and_quit));
    }
    ui::dialog("quit", if s.quitting { "Stopping servers" } else { "Quit Knife?" })
        .width(440.0)
        .open(true)
        .close_disabled(s.quitting)
        .on_close(|s: &mut State| {
            if !s.quitting {
                s.dialog = None
            }
        })
        .child(b)
        .footer(footer)
        .build(&u.k, layer);
}

fn confirm_view(s: &State, u: &Ui, layer: &mut Vec<El>) {
    let Some(c) = &s.confirm else { return };
    let mut b = col().w_full().gap(10.0).child(ui::label(u, c.body.clone()));
    if let Some((label, on)) = &c.option {
        let on = *on;
        b = b.child(ui::checkbox(u, "confirm-option", on, label, move |s| {
            if let Some((_, v)) = s.confirm.as_mut().and_then(|c| c.option.as_mut()) {
                *v = !on
            }
        }));
    }
    let footer = row()
        .gap(8.0)
        .child(el().grow(1.0))
        .child(ui::button(u, "confirm-cancel", "Cancel", Kind::Ghost, true, |s| s.confirm = None))
        .child(ui::button(u, "confirm-ok", &c.confirm, if c.danger { Kind::Danger } else { Kind::Primary }, true, |s| {
            if let Some(c) = s.confirm.take() {
                let opt = c.option.as_ref().is_some_and(|o| o.1);
                (c.action)(s, opt)
            }
        }));
    ui::alert("confirm", c.title.clone()).width(440.0).open(true).on_close(|s: &mut State| s.confirm = None).child(b).footer(footer).build(&u.k, layer);
}

/// Draw whichever dialogs are open, in stacking order.
pub fn view(s: &State, u: &Ui, layer: &mut Vec<El>) {
    match &s.dialog {
        Some(Dialog::Create(f)) => create_view(s, u, layer, f),
        Some(Dialog::Modpack(f)) => modpack_view(s, u, layer, f),
        Some(Dialog::Import(f)) => import_view(s, u, layer, f),
        Some(Dialog::Settings(f)) => app_settings_view(s, u, layer, f),
        Some(Dialog::Quit) => quit_view(s, u, layer),
        None => {}
    }
    if let Some(id) = s.eula_for {
        eula_view(s, u, layer, id);
    }
    confirm_view(s, u, layer);
    let _ = ToastKind::Info;
}
