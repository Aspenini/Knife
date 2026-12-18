//! Files: browse the server folder, edit text files, and create, rename, delete or import.

use crate::app::{Confirm, State};
use crate::ui::{self, Kind, Ui};
use chrono::{DateTime, Utc};
use knife_core::files::{self, FileEntry};
use knife_core::{ServerConfig, ServerId};
use rune::file_dialog::FileDialogOptions;
use rune::{col, el, row, El, ScrollSpec, TextEdit, Tx};

const TEXT_EXT: &[&str] = &[
    "properties", "yml", "yaml", "json", "json5", "toml", "txt", "cfg", "conf", "ini", "log", "md", "sh", "bat", "cmd", "ps1", "mcmeta", "csv", "xml", "lang", "secret", "list", "sk", "js", "snbt",
];

pub struct Editor {
    pub path: String,
    pub original: String,
    pub draft: TextEdit,
    pub modified: Option<DateTime<Utc>>,
    pub saving: bool,
    pub syntax_error: Option<String>,
    pub conflict: bool,
}

#[derive(Default)]
pub struct FilesUi {
    pub id: Option<ServerId>,
    pub dir: String,
    pub entries: Vec<FileEntry>,
    pub loaded: bool,
    pub selected: Vec<String>,
    pub editor: Option<Editor>,
    pub rename: Option<(String, TextEdit)>,
    /// New file (false) or folder (true), with its name.
    pub create: Option<(bool, TextEdit)>,
}

impl FilesUi {
    fn dirty(&self) -> bool {
        self.editor.as_ref().is_some_and(|e| e.draft.text != e.original)
    }
}

fn ext(name: &str) -> String {
    match name.rfind('.') {
        Some(i) if i > 0 => name[i + 1..].to_lowercase(),
        _ => String::new(),
    }
}

pub fn is_text(e: &FileEntry) -> bool {
    !e.dir && (TEXT_EXT.contains(&ext(&e.name).as_str()) || !e.name.contains('.'))
}

/// List `path` (the current folder when `None`).
pub fn load(s: &mut State, id: ServerId, path: Option<String>) {
    if s.files_ui.id != Some(id) {
        s.files_ui = FilesUi { id: Some(id), ..Default::default() };
    }
    let path = path.unwrap_or_else(|| s.files_ui.dir.clone());
    s.call(
        move |k| {
            let root = k.root_of(id)?;
            files::list(&root, &path).map(|e| (path, e))
        },
        move |s, (path, entries)| {
            if s.files_ui.id == Some(id) {
                s.files_ui.dir = path;
                s.files_ui.entries = entries;
                s.files_ui.loaded = true;
                s.files_ui.selected.clear();
            }
        },
    );
}

/// Run `then` now, or after asking to discard unsaved edits.
fn guard(s: &mut State, then: impl FnOnce(&mut State) + 'static) {
    if !s.files_ui.dirty() {
        return then(s);
    }
    let path = s.files_ui.editor.as_ref().map(|e| e.path.clone()).unwrap_or_default();
    s.ask(
        Confirm::new("Discard unsaved changes?", format!("Changes to {path} have not been saved."), "Discard", move |s, _| {
            s.files_ui.editor = None;
            then(s)
        })
        .danger(),
    );
}

fn navigate(s: &mut State, id: ServerId, path: String) {
    guard(s, move |s| {
        s.files_ui.editor = None;
        load(s, id, Some(path))
    });
}

pub fn open_file(s: &mut State, id: ServerId, path: String) {
    s.call(
        move |k| {
            let root = k.root_of(id)?;
            files::read_text(&root, &path).map(|f| (path, f))
        },
        |s, (path, f)| {
            s.files_ui.editor = Some(Editor { path, draft: TextEdit::new(&f.content), original: f.content, modified: f.modified, saving: false, syntax_error: None, conflict: false });
        },
    );
}

fn open_entry(s: &mut State, tx: &mut Tx, id: ServerId, e: &FileEntry) {
    if e.dir {
        return navigate(s, id, e.path.clone());
    }
    if !is_text(e) {
        match s.knife.root_of(id).and_then(|root| files::resolve(&root, &e.path)) {
            Ok(abs) => ui::open_path(s, tx, &abs),
            Err(err) => s.fail(&err),
        }
        return;
    }
    let path = e.path.clone();
    guard(s, move |s| open_file(s, id, path));
}

/// Save the open file. `force` skips the syntax check and, after a conflict, overwrites.
fn save(s: &mut State, force: bool) {
    let Some(id) = s.files_ui.id else { return };
    let Some(ed) = s.files_ui.editor.as_mut() else { return };
    if ed.saving {
        return;
    }
    let (path, content) = (ed.path.clone(), ed.draft.text.clone());
    if !force {
        if let Some(err) = knife_core::config::check_syntax(&path, &content) {
            ed.syntax_error = Some(err);
            return;
        }
    }
    let expected = if ed.conflict && force { None } else { ed.modified };
    ed.saving = true;
    let running = s.status(id).is_active();
    let p2 = path.clone();
    s.spawn_with(
        crate::app::blocking({
            let k = s.knife.clone();
            move || {
                let root = k.root_of(id)?;
                files::write_text(&root, &p2, &content, expected).map(|f| (f, content))
            }
        }),
        move |s, r| {
            let Some(ed) = s.files_ui.editor.as_mut().filter(|e| e.path == path) else { return };
            ed.saving = false;
            match r {
                Ok((f, content)) => {
                    ed.original = content;
                    ed.modified = f.modified;
                    ed.syntax_error = None;
                    ed.conflict = false;
                    let config = [".properties", ".yml", ".yaml", ".json", ".toml"].iter().any(|x| path.to_lowercase().ends_with(x));
                    if running && config {
                        s.info("Saved. Restart the server for changes to apply.");
                    } else {
                        s.success("Saved");
                    }
                }
                Err(e) if e.code() == "conflict" => ed.conflict = true,
                Err(e) => s.fail(&e),
            }
        },
    );
}

fn remove(s: &mut State, id: ServerId, paths: Vec<String>) {
    let label = if paths.len() == 1 { paths[0].rsplit('/').next().unwrap_or(&paths[0]).to_string() } else { format!("{} items", paths.len()) };
    s.ask(
        Confirm::new(format!("Delete {label}?"), "Deleted files are moved to the system trash.", "Delete", move |s, _| {
            let p2 = paths.clone();
            s.call(
                move |k| {
                    let root = k.root_of(id)?;
                    files::delete(&root, &p2)
                },
                move |s, _| {
                    if let Some(open) = s.files_ui.editor.as_ref().map(|e| e.path.clone()) {
                        if paths.iter().any(|p| open == *p || open.starts_with(&format!("{p}/"))) {
                            s.files_ui.editor = None;
                        }
                    }
                    load(s, id, None)
                },
            )
        })
        .danger(),
    );
}

fn commit_rename(s: &mut State, id: ServerId) {
    let Some((path, edit)) = s.files_ui.rename.take() else { return };
    let name = edit.text.trim().to_string();
    if name.is_empty() || path.rsplit('/').next() == Some(name.as_str()) {
        return;
    }
    let p2 = path.clone();
    s.call(
        move |k| {
            let root = k.root_of(id)?;
            files::rename(&root, &p2, &name)
        },
        move |s, new_path| {
            if let Some(ed) = s.files_ui.editor.as_mut().filter(|e| e.path == path) {
                ed.path = new_path;
            }
            load(s, id, None)
        },
    );
}

fn commit_create(s: &mut State, id: ServerId) {
    let Some((dir, edit)) = s.files_ui.create.take() else { return };
    let name = edit.text.trim().to_string();
    if name.is_empty() {
        return;
    }
    let parent = s.files_ui.dir.clone();
    s.call(
        move |k| {
            let root = k.root_of(id)?;
            files::create(&root, &parent, &name, dir)
        },
        move |s, path| {
            load(s, id, None);
            if !dir {
                open_file(s, id, path)
            }
        },
    );
}

fn import(s: &mut State, tx: &mut Tx, id: ServerId) {
    let _ = s;
    tx.open_files(FileDialogOptions { title: "Copy files into this folder".into(), ..Default::default() }, move |s: &mut State, r, _| {
        if let Ok(Some(sources)) = r {
            let parent = s.files_ui.dir.clone();
            s.call(
                move |k| {
                    let root = k.root_of(id)?;
                    files::import(&root, &parent, &sources)
                },
                move |s, added| {
                    s.success(format!("Copied {} item{}", added.len(), if added.len() == 1 { "" } else { "s" }));
                    load(s, id, None)
                },
            );
        }
    });
}

pub fn view(s: &State, u: &Ui, layer: &mut Vec<El>, srv: &ServerConfig) -> El {
    let id = srv.id;
    let f = &s.files_ui;

    // Breadcrumbs.
    let mut crumbs = row().gap(2.0).center_y().grow(1.0).shrink().min_w(0.0);
    crumbs = crumbs.child(ui::small_button(u, "crumb-root", &srv.name, Kind::Ghost, true, move |s| navigate(s, id, String::new())));
    let parts: Vec<&str> = if f.dir.is_empty() { Vec::new() } else { f.dir.split('/').collect() };
    for i in 0..parts.len() {
        let path = parts[..=i].join("/");
        crumbs = crumbs.child(ui::muted(u, "/")).child(ui::small_button(u, format!("crumb-{i}"), parts[i], Kind::Ghost, true, move |s| navigate(s, id, path.clone())));
    }
    let dir_abs = srv.path.join(&f.dir);
    let bar = row()
        .w_full()
        .h(48.0)
        .px(14.0)
        .gap(6.0)
        .center_y()
        .child(crumbs)
        .child(ui::small_button(u, "new-file", "New file", Kind::Ghost, true, |s| s.files_ui.create = Some((false, TextEdit::new("")))))
        .child(ui::small_button(u, "new-folder", "New folder", Kind::Ghost, true, |s| s.files_ui.create = Some((true, TextEdit::new("")))))
        .child(ui::small_button_tx(u, "import-files", "Import", Kind::Ghost, true, move |s, tx| import(s, tx, id)))
        .child(ui::small_button(u, "refresh-files", "Refresh", Kind::Ghost, true, move |s| load(s, id, None)))
        .child(ui::small_button_tx(u, "open-dir", "Open folder", Kind::Ghost, true, move |s, tx| ui::open_path(s, tx, &dir_abs)));
    let mut body = col().w_full().grow(1.0).shrink().min_h(0.0).child(bar).child(ui::divider(u));

    if let Some(ed) = &f.editor {
        let dirty = ed.draft.text != ed.original;
        let mut head = row()
            .w_full()
            .h(44.0)
            .px(16.0)
            .gap(8.0)
            .center_y()
            .child(ui::label(u, ed.path.clone()).font(u.mono()).grow(1.0).shrink().max_lines(1))
            .child(if dirty { ui::muted(u, "Unsaved") } else { el() })
            .child(ui::small_button(u, "editor-save", if ed.saving { "Saving..." } else { "Save" }, Kind::Primary, dirty && !ed.saving, |s| save(s, false)))
            .child(ui::small_button(u, "editor-close", "Close", Kind::Ghost, true, |s| guard(s, |s| s.files_ui.editor = None)));
        if let Some(err) = &ed.syntax_error {
            head = col().w_full().child(head).child(
                row()
                    .w_full()
                    .px(16.0)
                    .pb(8.0)
                    .gap(8.0)
                    .center_y()
                    .child(ui::note(u, u.p.err, format!("Syntax error: {err}")).grow(1.0).shrink())
                    .child(ui::small_button(u, "save-anyway", "Save anyway", Kind::Danger, true, |s| save(s, true))),
            );
        } else if ed.conflict {
            let path = ed.path.clone();
            head = col().w_full().child(head).child(
                row()
                    .w_full()
                    .px(16.0)
                    .pb(8.0)
                    .gap(8.0)
                    .center_y()
                    .child(ui::note(u, u.p.warn, "The file changed on disk since it was opened.").grow(1.0).shrink())
                    .child(ui::small_button(u, "conflict-reload", "Reload", Kind::Normal, true, move |s| {
                        s.files_ui.editor = None;
                        open_file(s, id, path.clone())
                    }))
                    .child(ui::small_button(u, "conflict-overwrite", "Overwrite", Kind::Danger, true, |s| save(s, true))),
            );
        }
        let editor = ui::text_area(u, "editor", &ed.draft, |s| s.files_ui.editor.as_mut().map(|e| &mut e.draft)).w_full().font(u.mono());
        body = body.child(head).child(col().w_full().grow(1.0).shrink().min_h(0.0).px(16.0).pb(16.0).child(editor.scroll(ScrollSpec { stick_bottom: false }).grow(1.0).shrink().min_h(0.0)));
    } else {
        let mut list = col().w_full();
        if !f.selected.is_empty() {
            let sel = f.selected.clone();
            list = list.child(
                row()
                    .w_full()
                    .px(16.0)
                    .py(6.0)
                    .gap(8.0)
                    .center_y()
                    .fill(u.p.subtle)
                    .child(ui::label(u, format!("{} selected", f.selected.len())).grow(1.0))
                    .child(ui::small_button(u, "clear-selection", "Clear", Kind::Ghost, true, |s| s.files_ui.selected.clear()))
                    .child(ui::small_button(u, "delete-selected", "Delete", Kind::Danger, true, move |s| remove(s, id, sel.clone()))),
            );
        }
        if !f.dir.is_empty() {
            let up = f.dir.rsplit_once('/').map(|x| x.0.to_string()).unwrap_or_default();
            list = list.child(
                row()
                    .key("file-up")
                    .w_full()
                    .h(36.0)
                    .px(16.0)
                    .center_y()
                    .hover_fill(u.p.hover)
                    .role("button")
                    .label("Up one folder")
                    .on_press(move |s: &mut State| navigate(s, id, up.clone()))
                    .child(ui::muted(u, "..")),
            );
        }
        if f.loaded && f.entries.is_empty() {
            list = list.child(ui::empty(u, "This folder is empty"));
        }
        for (i, e) in f.entries.iter().enumerate() {
            let on = f.selected.contains(&e.path);
            let p1 = e.path.clone();
            let entry = e.clone();
            let (e2, e3, e4) = (e.clone(), e.clone(), e.clone());
            let abs = srv.path.join(&e.path);
            let entries = vec![
                ui::item_tx_if(if e.dir { "Open" } else if is_text(e) { "Edit" } else { "Open with default app" }, true, move |s, tx| open_entry(s, tx, id, &e2)),
                ui::item("Rename", move |s| s.files_ui.rename = Some((e3.path.clone(), TextEdit::new(&e3.name)))),
                ui::item_tx_if("Show in folder", true, move |s, tx| ui::reveal_path(s, tx, &abs)),
                ui::Entry::Separator,
                ui::danger_item("Delete", true, move |s| {
                    let paths = if s.files_ui.selected.contains(&e4.path) { s.files_ui.selected.clone() } else { vec![e4.path.clone()] };
                    remove(s, id, paths)
                }),
            ];
            let name = text_name(u, e);
            let r = row()
                .w_full()
                .h(36.0)
                .px(16.0)
                .gap(10.0)
                .center_y()
                .fill(if on { u.p.subtle } else { u.p.bg })
                .child(ui::check(u, format!("file-{i}-select"), on, "Select", move |s| {
                    let sel = &mut s.files_ui.selected;
                    if let Some(pos) = sel.iter().position(|p| *p == p1) {
                        sel.remove(pos);
                    } else {
                        sel.push(p1.clone());
                    }
                }))
                .child(
                    row()
                        .key(format!("file-{i}"))
                        .grow(1.0)
                        .shrink()
                        .h_full()
                        .gap(10.0)
                        .center_y()
                        .role("button")
                        .label(e.name.clone())
                        .hover_fill(u.p.hover)
                        .on_press(move |s: &mut State, tx: &mut Tx| open_entry(s, tx, id, &entry))
                        .child(name)
                        .child(ui::muted(u, if e.dir { String::new() } else { ui::bytes(e.size) }).w(80.0))
                        .child(ui::muted(u, e.modified.map(ui::relative).unwrap_or_default()).w(110.0)),
                );
            list = list.child(ui::context_menu(u, s, layer, &format!("file-{i}-menu"), r, entries));
        }
        body = body.child(list.scroll(ScrollSpec { stick_bottom: false }).grow(1.0).shrink().min_h(0.0));
    }

    if let Some((path, edit)) = &f.rename {
        let old = path.rsplit('/').next().unwrap_or(path).to_string();
        let footer = row()
            .gap(8.0)
            .child(el().grow(1.0))
            .child(ui::button(u, "file-rename-cancel", "Cancel", Kind::Ghost, true, |s| s.files_ui.rename = None))
            .child(ui::button(u, "file-rename-ok", "Rename", Kind::Primary, !edit.text.trim().is_empty() && edit.text.trim() != old, move |s| commit_rename(s, id)));
        ui::dialog("file-rename", format!("Rename {old}"))
            .width(400.0)
            .open(true)
            .on_close(|s: &mut State| s.files_ui.rename = None)
            .child(ui::input_submit(u, "file-rename-input", edit, "Name", |s| s.files_ui.rename.as_mut().map(|r| &mut r.1), move |s| commit_rename(s, id)).w_full())
            .footer(footer)
            .build(&u.k, layer);
    }
    if let Some((dir, edit)) = &f.create {
        let footer = row()
            .gap(8.0)
            .child(el().grow(1.0))
            .child(ui::button(u, "file-create-cancel", "Cancel", Kind::Ghost, true, |s| s.files_ui.create = None))
            .child(ui::button(u, "file-create-ok", "Create", Kind::Primary, !edit.text.trim().is_empty(), move |s| commit_create(s, id)));
        ui::dialog("file-create", if *dir { "New folder" } else { "New file" })
            .width(400.0)
            .open(true)
            .on_close(|s: &mut State| s.files_ui.create = None)
            .child(ui::input_submit(u, "file-create-input", edit, if *dir { "Folder name" } else { "File name, e.g. notes.txt" }, |s| s.files_ui.create.as_mut().map(|c| &mut c.1), move |s| commit_create(s, id)).w_full())
            .footer(footer)
            .build(&u.k, layer);
    }
    body
}

fn text_name(u: &Ui, e: &FileEntry) -> El {
    let label = if e.dir { format!("{}/", e.name) } else { e.name.clone() };
    rune::text(label).font(u.body()).color(if e.dir || is_text(e) { u.p.text } else { u.p.muted }).grow(1.0).shrink().max_lines(1)
}
