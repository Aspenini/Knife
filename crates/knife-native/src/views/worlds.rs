//! Worlds: the server's worlds, which one is active, generation settings (fixed once a
//! world exists) and per-world game rules (changeable any time).

use crate::app::{Confirm, State};
use crate::ui::{self, Kind, Ui};
use knife_core::backups::BackupScope;
use knife_core::backup_ops::CreateBackup;
use knife_core::tasks::TaskState;
use knife_core::world_ops::{CreateWorld, WorldsView};
use knife_core::worlds::{Generation, WorldInfo};
use knife_core::{GameRulesView, ServerConfig, ServerId};
use rune::file_dialog::FileDialogOptions;
use rune::{col, el, row, El, ScrollSpec, TextEdit};
use std::collections::HashMap;
use std::path::PathBuf;

pub struct GenDraft {
    pub seed: TextEdit,
    pub level_type: String,
    pub structures: bool,
    pub hardcore: bool,
    pub generator_settings: TextEdit,
}

impl GenDraft {
    fn from(g: &Generation) -> GenDraft {
        GenDraft {
            seed: TextEdit::new(&g.seed),
            level_type: g.level_type.clone(),
            structures: g.structures,
            hardcore: g.hardcore,
            generator_settings: TextEdit::new(&g.generator_settings),
        }
    }
    fn get(&self) -> Generation {
        Generation {
            seed: self.seed.text.trim().to_string(),
            level_type: self.level_type.clone(),
            structures: self.structures,
            hardcore: self.hardcore,
            generator_settings: self.generator_settings.text.trim().to_string(),
        }
    }
}

pub struct NewWorld {
    pub import: bool,
    pub name: TextEdit,
    pub gen: GenDraft,
    pub activate: bool,
    pub source: Option<PathBuf>,
    pub busy: bool,
    pub error: Option<String>,
}

#[derive(Default)]
pub struct WorldsUi {
    pub id: Option<ServerId>,
    pub view: Option<WorldsView>,
    pub selected: Option<String>,
    pub gen: Option<GenDraft>,
    pub rules: Option<GameRulesView>,
    pub rule_edits: HashMap<String, String>,
    pub rule_texts: HashMap<String, TextEdit>,
    pub rule_filter: Option<TextEdit>,
    pub new_world: Option<NewWorld>,
    pub rename: Option<(String, TextEdit, Option<String>)>,
}

fn world(w: &WorldsUi) -> Option<&WorldInfo> {
    let v = w.view.as_ref()?;
    v.worlds.iter().find(|x| Some(&x.name) == w.selected.as_ref())
}

pub fn load(s: &mut State, id: ServerId) {
    s.worlds_ui.id = Some(id);
    s.call(move |k| k.worlds(id), move |s, v| updated(s, id, v, None));
}

/// Show a new [`WorldsView`], optionally selecting `name`.
fn updated(s: &mut State, id: ServerId, v: WorldsView, name: Option<String>) {
    if s.worlds_ui.id != Some(id) {
        return;
    }
    let w = &mut s.worlds_ui;
    if let Some(n) = name {
        w.selected = Some(n);
    }
    if !w.selected.as_ref().is_some_and(|sel| v.worlds.iter().any(|x| &x.name == sel)) {
        w.selected = Some(v.active.clone());
    }
    w.view = Some(v);
    select_world(s, id);
}

fn select_world(s: &mut State, id: ServerId) {
    let w = &mut s.worlds_ui;
    let info = world(w).cloned();
    w.gen = info.as_ref().filter(|x| !x.generated).and_then(|x| x.generation.as_ref()).map(GenDraft::from);
    w.rules = None;
    w.rule_edits.clear();
    w.rule_texts.clear();
    if let Some(info) = info.filter(|x| x.generated) {
        let name = info.name.clone();
        s.call(move |k| k.world_game_rules(id, Some(&name)), move |s, r| {
            if s.worlds_ui.selected.as_deref() == Some(r.world.as_str()) || s.worlds_ui.selected.is_some() {
                s.worlds_ui.rule_texts = r.rules.iter().filter(|x| !x.boolean).map(|x| (x.name.clone(), TextEdit::new(&x.value))).collect();
                s.worlds_ui.rules = Some(r);
            }
        });
    }
}

fn random_seed() -> String {
    (uuid::Uuid::new_v4().as_u64_pair().0 as i64).to_string()
}

fn make_active(s: &mut State, id: ServerId, name: String, generated: bool) {
    s.call(move |k| k.set_active_world(id, &name), move |s, v| {
        let n = v.active.clone();
        updated(s, id, v, None);
        s.success(if generated { format!("{n} loads on the next start") } else { format!("{n} is generated on the next start") });
    });
}

fn back_up(s: &mut State, id: ServerId, name: String) {
    s.call_task(
        move |k| k.create_backup(id, CreateBackup { scope: BackupScope::Worlds { names: vec![name] }, note: String::new() }),
        |s, t| {
            if t.state == TaskState::Completed {
                s.toast(crate::app::ToastKind::Success, "World backed up", Some("See the Backups tab.".into()))
            }
        },
    );
}

fn remove(s: &mut State, id: ServerId, w: &WorldInfo) {
    let folders = if w.folders.len() > 1 { format!(" ({})", w.folders.join(", ")) } else { String::new() };
    let body = if w.generated {
        format!(
            "The world's folders{folders} are moved to the trash.{}",
            if w.active { " This is the active world: the server generates a new one with the same name on its next start." } else { "" }
        )
    } else {
        "This world has not been generated yet. Its settings are discarded.".to_string()
    };
    let name = w.name.clone();
    s.ask(Confirm::new(format!("Delete {}?", w.name), body, "Delete", move |s, _| s.call(move |k| k.delete_world(id, &name), move |s, v| updated(s, id, v, None))).danger());
}

fn apply_rules(s: &mut State, id: ServerId) {
    let w = &s.worlds_ui;
    let Some(name) = w.selected.clone() else { return };
    let mut changes = w.rule_edits.clone();
    if let Some(r) = &w.rules {
        for rule in r.rules.iter().filter(|x| !x.boolean) {
            if let Some(t) = w.rule_texts.get(&rule.name) {
                if t.text.trim() != rule.value {
                    changes.insert(rule.name.clone(), t.text.trim().to_string());
                }
            }
        }
    }
    s.call(move |k| k.set_world_game_rules(id, Some(&name), changes), move |s, _| {
        s.success("Game rules updated");
        select_world(s, id);
    });
}

fn open_new(s: &mut State) {
    let Some(v) = &s.worlds_ui.view else { return };
    let taken: Vec<String> = v.worlds.iter().map(|w| w.name.to_lowercase()).collect();
    let name = (2..).map(|i| format!("world{i}")).find(|n| !taken.contains(n)).unwrap();
    s.worlds_ui.new_world = Some(NewWorld { import: false, name: TextEdit::new(&name), gen: GenDraft::from(&v.defaults), activate: !v.running, source: None, busy: false, error: None });
}

fn submit_new(s: &mut State) {
    let Some(id) = s.worlds_ui.id else { return };
    let running = s.worlds_ui.view.as_ref().is_some_and(|v| v.running);
    let Some(nw) = s.worlds_ui.new_world.as_mut() else { return };
    let name = nw.name.text.trim().to_string();
    nw.busy = true;
    nw.error = None;
    if nw.import {
        let Some(source) = nw.source.clone() else { return };
        let n = Some(name.clone()).filter(|n| !n.is_empty());
        let k = s.knife.clone();
        s.spawn_with(crate::app::blocking(move || k.import_world(id, source, n)), move |s, r| match r {
            Ok(task) => {
                s.worlds_ui.new_world = None;
                s.when_done(task, move |s, t| {
                    if t.state == TaskState::Completed {
                        s.success(format!("Imported {name}"));
                        if s.worlds_ui.id == Some(id) {
                            s.worlds_ui.selected = Some(name.clone());
                            load(s, id)
                        }
                    }
                });
            }
            Err(e) => {
                if let Some(nw) = s.worlds_ui.new_world.as_mut() {
                    nw.busy = false;
                    nw.error = Some(e.to_string());
                }
            }
        });
    } else {
        let req = CreateWorld { name: name.clone(), generation: nw.gen.get(), activate: nw.activate && !running };
        let activated = req.activate;
        let k = s.knife.clone();
        s.spawn_with(crate::app::blocking(move || k.create_world(id, req)), move |s, r| match r {
            Ok(v) => {
                s.worlds_ui.new_world = None;
                s.success(if activated { format!("{name} is now the active world. It is generated on the next start.") } else { format!("{name} added") });
                updated(s, id, v, Some(name));
            }
            Err(e) => {
                if let Some(nw) = s.worlds_ui.new_world.as_mut() {
                    nw.busy = false;
                    nw.error = Some(e.to_string());
                }
            }
        });
    }
}

// ---- view ---------------------------------------------------------------------------

fn level_type_label(v: &WorldsView, t: &str) -> String {
    let bare = |x: &str| x.trim_start_matches("minecraft:").to_string();
    v.level_types.iter().find(|o| bare(&o.value) == bare(t)).map(|o| o.label.clone()).unwrap_or_else(|| bare(t))
}

fn dimension(d: &str) -> String {
    match d {
        "minecraft:overworld" => "Overworld".into(),
        "minecraft:the_nether" => "Nether".into(),
        "minecraft:the_end" => "End".into(),
        _ => d.trim_start_matches("minecraft:").to_string(),
    }
}

/// Generation controls, shared by the pending-world editor and the new-world dialog.
/// `lens` finds the draft in the state.
fn gen_editor(s: &State, u: &Ui, layer: &mut Vec<El>, v: &WorldsView, g: &GenDraft, prefix: &str, lens: fn(&mut State) -> Option<&mut GenDraft>) -> El {
    let mut types: Vec<(String, String)> = v.level_types.iter().map(|o| (o.value.clone(), o.label.clone())).collect();
    if !g.level_type.is_empty() && !types.iter().any(|t| t.0 == g.level_type) {
        types.push((g.level_type.clone(), g.level_type.clone()));
    }
    let (structures, hardcore) = (g.structures, g.hardcore);
    let mut c = col()
        .w_full()
        .gap(2.0)
        .child(ui::setting(
            u,
            "Seed",
            Some("Empty picks a random seed."),
            row()
                .gap(6.0)
                .center_y()
                .child(ui::input(u, format!("{prefix}-seed"), &g.seed, "Random", move |s| lens(s).map(|g| &mut g.seed)).w(220.0))
                .child(ui::small_button(u, format!("{prefix}-dice"), "Random", Kind::Ghost, true, move |s| {
                    if let Some(g) = lens(s) {
                        g.seed = TextEdit::new(random_seed())
                    }
                })),
        ))
        .child(ui::setting(
            u,
            "World type",
            None,
            ui::select(u, s, layer, &format!("{prefix}-type"), &types, Some(&g.level_type), 200.0, move |s, val| {
                if let Some(g) = lens(s) {
                    g.level_type = val.to_string()
                }
            }),
        ))
        .child(ui::setting(
            u,
            "Generate structures",
            Some("Villages, temples, strongholds and the like."),
            ui::switch(u, format!("{prefix}-structures"), structures, "Generate structures", move |s| {
                if let Some(g) = lens(s) {
                    g.structures = !structures
                }
            }),
        ))
        .child(ui::setting(
            u,
            "Hardcore",
            Some("One life: players become spectators when they die."),
            ui::switch(u, format!("{prefix}-hardcore"), hardcore, "Hardcore", move |s| {
                if let Some(g) = lens(s) {
                    g.hardcore = !hardcore
                }
            }),
        ));
    if g.level_type.contains("flat") || !g.generator_settings.text.is_empty() {
        c = c.child(ui::setting_stacked(
            u,
            "Generator settings",
            Some("JSON for superflat layers or a custom generator. Leave empty for the default."),
            ui::input(u, format!("{prefix}-generator"), &g.generator_settings, "{}", move |s| lens(s).map(|g| &mut g.generator_settings)).w_full(),
        ));
    }
    c
}

pub fn view(s: &State, u: &Ui, layer: &mut Vec<El>, srv: &ServerConfig) -> El {
    let id = srv.id;
    let w = &s.worlds_ui;
    let Some(v) = &w.view else { return ui::empty(u, "Loading...") };
    let stopped = s.stopped(id);

    // The list.
    let mut list = col().key("world-list").w(250.0).h_full().padding(10.0).gap(4.0);
    list = list.child(
        row()
            .w_full()
            .pb(6.0)
            .center_y()
            .child(ui::caption(u, "Worlds").grow(1.0))
            .child(ui::small_button(u, "world-add", "Add world", Kind::Normal, true, open_new)),
    );
    for (i, x) in v.worlds.iter().enumerate() {
        let on = w.selected.as_ref() == Some(&x.name);
        let name = x.name.clone();
        let mut sub = Vec::new();
        if x.active {
            sub.push("Active".to_string());
        }
        sub.push(if x.generated { ui::bytes(x.size) } else { "Not generated yet".to_string() });
        list = list.child(
            col()
                .key(format!("world-{i}"))
                .w_full()
                .px(10.0)
                .py(8.0)
                .gap(2.0)
                .radius(6.0)
                .fill(if on { u.p.subtle } else { u.p.bg })
                .hover_fill(if on { u.p.subtle } else { u.p.hover })
                .role("button")
                .label(x.name.clone())
                .focusable(true)
                .on_press(move |s: &mut State| {
                    s.worlds_ui.selected = Some(name.clone());
                    select_world(s, id)
                })
                .child(ui::label(u, x.name.clone()))
                .child(rune::text(sub.join(" · ")).font(u.small()).color(if x.active { u.p.accent } else { u.p.muted })),
        );
    }

    // The selected world.
    let mut detail = col().w_full().max_w(720.0).px(28.0).py(22.0).gap(6.0);
    if let Some(x) = world(w) {
        let mut facts = Vec::new();
        if let Some(mc) = &x.minecraft_version {
            facts.push(format!("Minecraft {mc}"));
        }
        if x.generated {
            facts.push(ui::bytes(x.size));
        }
        if let Some(t) = x.last_played {
            facts.push(format!("played {}", ui::relative(t)));
        }
        if let Some(d) = &x.difficulty {
            facts.push(d.clone());
        }
        let name = x.name.clone();
        let mut actions = row().gap(6.0).center_y();
        if !x.active {
            let (n, g) = (name.clone(), x.generated);
            actions = actions.child(ui::small_button(u, "world-activate", "Make active", Kind::Primary, stopped, move |s| make_active(s, id, n.clone(), g)));
        }
        if x.generated {
            let n = name.clone();
            actions = actions.child(ui::small_button(u, "world-backup", "Back up", Kind::Normal, true, move |s| back_up(s, id, n.clone())));
        }
        let x2 = x.clone();
        let n2 = name.clone();
        let folder = srv.path.join(&x.name);
        let entries = vec![
            ui::item_if("Rename", stopped, move |s| s.worlds_ui.rename = Some((n2.clone(), TextEdit::new(&n2), None))),
            ui::item_tx_if("Show in folder", x.generated, move |s, tx| ui::reveal_path(s, tx, &folder)),
            ui::Entry::Separator,
            ui::danger_item("Delete", stopped, move |s| remove(s, id, &x2)),
        ];
        actions = actions.child(ui::menu(u, s, layer, "world-menu", "More", entries));
        detail = detail.child(
            row()
                .w_full()
                .gap(12.0)
                .center_y()
                .child(col().grow(1.0).shrink().gap(3.0).child(ui::heading(u, x.name.clone())).child(ui::muted(u, facts.join(" · "))))
                .child(actions),
        );
        if !stopped && !x.active {
            detail = detail.child(ui::muted(u, "Stop the server to switch, rename or delete worlds."));
        }

        // Generation.
        detail = detail.child(ui::divider(u).mt(10.0)).child(row().w_full().pt(8.0).gap(8.0).center_y().child(ui::strong(u, "Generation")).child(ui::muted(u, if x.generated {
            "Fixed: these were used when the world was created."
        } else {
            "Used once, when the server first generates this world."
        })));
        match (&w.gen, &x.generation) {
            (Some(g), Some(saved)) => {
                detail = detail.child(gen_editor(s, u, layer, v, g, "pending", |s| s.worlds_ui.gen.as_mut()));
                let dirty = g.get() != *saved;
                if dirty {
                    let n = name.clone();
                    detail = detail.child(row().w_full().child(el().grow(1.0)).child(ui::small_button(u, "gen-save", "Save generation settings", Kind::Primary, true, move |s| {
                        let Some(g) = s.worlds_ui.gen.as_ref().map(|g| g.get()) else { return };
                        let n = n.clone();
                        s.call(move |k| k.update_pending_world(id, &n, g), move |s, v| {
                            updated(s, id, v, None);
                            s.success("Generation settings saved")
                        });
                    })));
                }
            }
            _ => {
                let g = x.generation.clone();
                let seed = g.as_ref().map(|g| g.seed.clone()).filter(|x| !x.is_empty());
                let mut facts = col().w_full().gap(4.0);
                let fact = |label: &str, value: String| row().w_full().gap(12.0).child(ui::muted(u, label.to_string()).w(150.0)).child(ui::label(u, value));
                if let Some(seed) = &seed {
                    let sd = seed.clone();
                    facts = facts.child(row().w_full().gap(12.0).center_y().child(ui::muted(u, "Seed").w(150.0)).child(ui::label(u, seed.clone()).font(u.mono())).child(ui::small_button_tx(
                        u,
                        "seed-copy",
                        "Copy",
                        Kind::Ghost,
                        true,
                        move |s, tx| {
                            tx.copy(sd.clone());
                            s.info("Copied the seed")
                        },
                    )));
                }
                if let Some(g) = &g {
                    facts = facts
                        .child(fact("World type", level_type_label(v, &g.level_type)))
                        .child(fact("Structures", if g.structures { "Yes".into() } else { "No".into() }))
                        .child(fact("Hardcore", if g.hardcore { "Yes".into() } else { "No".into() }));
                }
                if let Some(sp) = x.spawn {
                    facts = facts.child(fact("Spawn", format!("{}, {}, {}", sp[0], sp[1], sp[2])));
                }
                if !x.dimensions.is_empty() {
                    facts = facts.child(fact("Dimensions", x.dimensions.iter().map(|d| dimension(d)).collect::<Vec<_>>().join(", ")));
                }
                if let Some(c) = x.created {
                    facts = facts.child(fact("Created", ui::local_time(c)));
                }
                detail = detail.child(facts.pt(4.0));
            }
        }

        // Game rules.
        if x.generated {
            detail = detail.child(ui::divider(u).mt(10.0)).child(row().w_full().pt(8.0).gap(8.0).center_y().child(ui::strong(u, "Game rules")).child(ui::muted(u, "Can be changed any time.")));
            match &w.rules {
                None => detail = detail.child(ui::muted(u, "Loading...")),
                Some(r) if !r.available => detail = detail.child(ui::muted(u, "Game rules can be changed once the world has been generated.")),
                Some(r) => {
                    if r.running {
                        detail = detail.child(ui::muted(u, "The server is running: changes are applied right away with /gamerule."));
                    }
                    let filter = w.rule_filter.as_ref().map(|f| f.text.trim().to_lowercase()).unwrap_or_default();
                    let empty_filter = TextEdit::new("");
                    detail = detail.child(
                        ui::input(u, "rule-filter", w.rule_filter.as_ref().unwrap_or(&empty_filter), "Filter rules", |s| {
                            let w = &mut s.worlds_ui;
                            Some(w.rule_filter.get_or_insert_with(|| TextEdit::new("")))
                        })
                        .w(260.0),
                    );
                    for rule in r.rules.iter().filter(|x| filter.is_empty() || x.label.to_lowercase().contains(&filter) || x.name.to_lowercase().contains(&filter)) {
                        let key = rule.name.clone();
                        let ctl = if rule.boolean {
                            let on = w.rule_edits.get(&rule.name).unwrap_or(&rule.value) == "true";
                            ui::switch(u, format!("rule-{key}"), on, &rule.label, move |s| {
                                s.worlds_ui.rule_edits.insert(key.clone(), (!on).to_string());
                            })
                        } else {
                            match w.rule_texts.get(&rule.name) {
                                Some(t) => ui::input(u, format!("rule-{key}"), t, "", move |s| s.worlds_ui.rule_texts.get_mut(key.as_str())).w(110.0),
                                None => el(),
                            }
                        };
                        detail = detail.child(ui::setting(u, &rule.label, Some(&rule.name), ctl));
                    }
                    let dirty = w.rule_edits.iter().any(|(k, val)| r.rules.iter().any(|x| &x.name == k && &x.value != val))
                        || r.rules.iter().any(|x| !x.boolean && w.rule_texts.get(&x.name).is_some_and(|t| t.text.trim() != x.value));
                    detail = detail.child(row().w_full().pt(8.0).gap(8.0).child(el().grow(1.0)).child(ui::small_button(u, "rules-discard", "Discard", Kind::Ghost, dirty, move |s| select_world(s, id))).child(ui::small_button(
                        u,
                        "rules-apply",
                        "Apply game rules",
                        Kind::Primary,
                        dirty,
                        move |s| apply_rules(s, id),
                    )));
                }
            }
        }
    }

    if let Some(nw) = &w.new_world {
        new_world_dialog(s, u, layer, v, nw);
    }
    if let Some((old, edit, err)) = &w.rename {
        let old = old.clone();
        let mut b = col().w_full().gap(8.0).child(ui::input_submit(u, "world-rename-input", edit, "Name", |s| s.worlds_ui.rename.as_mut().map(|r| &mut r.1), move |s| rename(s, id)).w_full());
        if let Some(e) = err {
            b = b.child(ui::note(u, u.p.err, e.clone()));
        }
        let footer = row()
            .gap(8.0)
            .child(el().grow(1.0))
            .child(ui::button(u, "world-rename-cancel", "Cancel", Kind::Ghost, true, |s| s.worlds_ui.rename = None))
            .child(ui::button(u, "world-rename-ok", "Rename", Kind::Primary, !edit.text.trim().is_empty() && edit.text.trim() != old, move |s| rename(s, id)));
        ui::dialog("world-rename", "Rename world").width(380.0).open(true).on_close(|s: &mut State| s.worlds_ui.rename = None).child(b).footer(footer).build(&u.k, layer);
    }

    row()
        .w_full()
        .grow(1.0)
        .shrink()
        .min_h(0.0)
        .child(list.scroll(ScrollSpec { stick_bottom: false }))
        .child(el().w(1.0).h_full().fill(u.p.border))
        .child(detail.scroll(ScrollSpec { stick_bottom: false }).grow(1.0).shrink().min_w(0.0).h_full())
}

fn rename(s: &mut State, id: ServerId) {
    let Some((old, edit, _)) = s.worlds_ui.rename.as_ref() else { return };
    let (old, new) = (old.clone(), edit.text.trim().to_string());
    let n2 = new.clone();
    let k = s.knife.clone();
    s.spawn_with(crate::app::blocking(move || k.rename_world(id, &old, &n2)), move |s, r| match r {
        Ok(v) => {
            s.worlds_ui.rename = None;
            updated(s, id, v, Some(new));
        }
        Err(e) => {
            if let Some(r) = s.worlds_ui.rename.as_mut() {
                r.2 = Some(e.to_string())
            }
        }
    });
}

fn new_world_dialog(s: &State, u: &Ui, layer: &mut Vec<El>, v: &WorldsView, nw: &NewWorld) {
    let mut b = col().w_full().gap(8.0);
    b = b.child(ui::tabs(u, "new-world-mode", &["Create".to_string(), "Import".to_string()], if nw.import { 1 } else { 0 }, |s, i| {
        if let Some(nw) = s.worlds_ui.new_world.as_mut() {
            nw.import = i == 1
        }
    }));
    b = b.child(ui::setting(u, "Name", Some("The world's folder name."), ui::input(u, "new-world-name", &nw.name, "world2", |s| s.worlds_ui.new_world.as_mut().map(|n| &mut n.name)).w(220.0)));
    if nw.import {
        let picked = nw.source.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| "Nothing chosen".into());
        b = b
            .child(ui::muted(u, "Import a world folder, or a .zip with a world inside. It is copied into the server."))
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .center_y()
                    .child(ui::label(u, picked).grow(1.0).shrink().max_lines(1))
                    .child(ui::small_button_tx(u, "pick-folder", "Folder", Kind::Normal, true, |_, tx| {
                        tx.open_folder(FileDialogOptions { title: "Select a world folder".into(), ..Default::default() }, |s: &mut State, r, _| {
                            if let Ok(Some(p)) = r {
                                picked_source(s, p, false)
                            }
                        });
                    }))
                    .child(ui::small_button_tx(u, "pick-zip", "Zip file", Kind::Normal, true, |_, tx| {
                        tx.open_file(FileDialogOptions { title: "Select a world archive".into(), filters: vec![("World archive".into(), vec!["zip".into()])], ..Default::default() }, |s: &mut State, r, _| {
                            if let Ok(Some(p)) = r {
                                picked_source(s, p, true)
                            }
                        });
                    })),
            );
    } else {
        b = b.child(ui::caption(u, "Generation")).child(gen_editor(s, u, layer, v, &nw.gen, "new", |s| s.worlds_ui.new_world.as_mut().map(|n| &mut n.gen)));
        if v.running {
            b = b.child(ui::muted(u, "The server is running, so the new world can be made active after it stops."));
        } else {
            let on = nw.activate;
            b = b.child(ui::checkbox(u, "new-world-activate", on, "Make it the active world", move |s| {
                if let Some(nw) = s.worlds_ui.new_world.as_mut() {
                    nw.activate = !on
                }
            }));
        }
    }
    if let Some(e) = &nw.error {
        b = b.child(ui::note(u, u.p.err, e.clone()));
    }
    let ready = !nw.busy && !nw.name.text.trim().is_empty() && (!nw.import || nw.source.is_some());
    let footer = row()
        .gap(8.0)
        .child(el().grow(1.0))
        .child(ui::button(u, "new-world-cancel", "Cancel", Kind::Ghost, !nw.busy, |s| s.worlds_ui.new_world = None))
        .child(ui::button(u, "new-world-ok", if nw.import { "Import" } else { "Add world" }, Kind::Primary, ready, submit_new));
    ui::dialog("new-world", "Add a world").width(560.0).open(true).on_close(|s: &mut State| s.worlds_ui.new_world = None).child(b).footer(footer).build(&u.k, layer);
}

fn picked_source(s: &mut State, p: PathBuf, zip: bool) {
    let taken: Vec<String> = s.worlds_ui.view.as_ref().map(|v| v.worlds.iter().map(|w| w.name.to_lowercase()).collect()).unwrap_or_default();
    let Some(nw) = s.worlds_ui.new_world.as_mut() else { return };
    let base = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let stem = if zip { base.trim_end_matches(".zip").trim_end_matches(".ZIP").to_string() } else { base };
    if !stem.is_empty() && !taken.contains(&stem.to_lowercase()) {
        let clean: String = stem.chars().map(|c| if c.is_ascii_alphanumeric() || " _-.()".contains(c) { c } else { '_' }).collect();
        nw.name = TextEdit::new(&clean);
    }
    nw.source = Some(p);
}
