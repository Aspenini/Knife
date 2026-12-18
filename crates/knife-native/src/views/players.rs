//! Players: who is online, operators, the whitelist and bans.

use crate::app::{Confirm, State};
use crate::ui::{self, Kind, Ui};
use knife_core::instance::Status;
use knife_core::players::{ListEntry, ListKind};
use knife_core::{PlayerAction, PlayersView, ServerConfig, ServerId};
use rune::{col, el, row, El, ScrollSpec, TextEdit};
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum PTab {
    #[default]
    Online,
    Ops,
    Whitelist,
    Bans,
}

pub struct PlayersUi {
    pub id: Option<ServerId>,
    pub tab: PTab,
    pub data: Option<PlayersView>,
    pub name: TextEdit,
    pub reason: TextEdit,
    pub ban_ip: bool,
}

impl Default for PlayersUi {
    fn default() -> Self {
        PlayersUi { id: None, tab: PTab::Online, data: None, name: TextEdit::new(""), reason: TextEdit::new(""), ban_ip: false }
    }
}

pub fn load(s: &mut State, id: ServerId) {
    s.players_ui.id = Some(id);
    s.call(move |k| k.players(id), move |s, v| {
        if s.players_ui.id == Some(id) {
            s.players_ui.data = Some(v)
        }
    });
}

fn change(s: &mut State, id: ServerId, list: ListKind, add: bool, key: String, reason: Option<String>) {
    let k = s.knife.clone();
    let running = s.status(id) == Status::Running;
    s.spawn(async move { k.change_player_list(id, list, add, key, reason).await }, move |s, _| {
        // A running server reports the change itself (PlayersChanged).
        if !running {
            load(s, id)
        }
    });
}

fn action(s: &mut State, id: ServerId, player: String, a: PlayerAction) {
    s.call(move |k| k.player_action(id, &player, a), |_, _| {});
}

fn add_entry(s: &mut State) {
    let Some(id) = s.selected else { return };
    let p = &mut s.players_ui;
    let key = p.name.text.trim().to_string();
    if key.is_empty() {
        return;
    }
    let (list, reason) = match p.tab {
        PTab::Ops => (ListKind::Ops, None),
        PTab::Whitelist => (ListKind::Whitelist, None),
        _ => (if p.ban_ip { ListKind::BannedIps } else { ListKind::BannedPlayers }, Some(p.reason.text.trim().to_string()).filter(|r| !r.is_empty())),
    };
    p.name = TextEdit::new("");
    p.reason = TextEdit::new("");
    change(s, id, list, true, key, reason);
}

fn ban(s: &mut State, id: ServerId, player: String) {
    s.ask(
        Confirm::new(format!("Ban {player}?"), format!("{player} is disconnected and cannot join again until unbanned."), "Ban", move |s, _| {
            change(s, id, ListKind::BannedPlayers, true, player, None)
        })
        .danger(),
    );
}

fn set_whitelist(s: &mut State, id: ServerId, on: bool) {
    let running = s.status(id) == Status::Running;
    s.call(
        move |k| {
            k.update_properties(id, HashMap::from([("white-list".to_string(), on.to_string())]))?;
            if running {
                k.send_command(id, if on { "whitelist on" } else { "whitelist off" })?;
            }
            Ok(())
        },
        move |s, _| load(s, id),
    );
}

fn initials(n: &str) -> String {
    n.chars().take(2).collect::<String>().to_uppercase()
}

fn avatar(u: &Ui, name: &str) -> El {
    row().size(28.0, 28.0).radius(5.0).fill(u.p.subtle).center().child(rune::text(initials(name)).font(u.k.ty.text_xsmall_medium).color(u.p.muted))
}

pub fn view(s: &State, u: &Ui, layer: &mut Vec<El>, srv: &ServerConfig) -> El {
    let id = srv.id;
    let proxy = srv.kind.is_proxy();
    let p = &s.players_ui;
    let rt = s.runtimes.get(&id);
    let online: Vec<String> = rt.map(|r| r.players.clone()).unwrap_or_default();
    let running = s.status(id) == Status::Running;
    let data = p.data.as_ref();
    let is_op = |n: &str| data.is_some_and(|d| d.ops.iter().any(|o| o.name.as_deref().is_some_and(|x| x.eq_ignore_ascii_case(n))));
    let whitelisted = |n: &str| data.is_some_and(|d| d.whitelist.iter().any(|o| o.name.as_deref().is_some_and(|x| x.eq_ignore_ascii_case(n))));

    let online_label = if online.is_empty() { "Online".to_string() } else { format!("Online ({})", online.len()) };
    let tabs: Vec<(PTab, String)> = if proxy {
        vec![(PTab::Online, online_label)]
    } else {
        vec![(PTab::Online, online_label), (PTab::Ops, "Operators".into()), (PTab::Whitelist, "Whitelist".into()), (PTab::Bans, "Bans".into())]
    };
    let labels: Vec<String> = tabs.iter().map(|t| t.1.clone()).collect();
    let current = tabs.iter().position(|t| t.0 == p.tab).unwrap_or(0);
    let order: Vec<PTab> = tabs.iter().map(|t| t.0).collect();
    let mut bar = row().w_full().h(52.0).px(20.0).gap(12.0).center_y().child(ui::tabs(u, "players-tabs", &labels, current, move |s, i| {
        s.players_ui.tab = order[i];
    }));
    if p.tab == PTab::Whitelist {
        if let Some(d) = data {
            let on = d.whitelist_enabled;
            bar = bar
                .child(ui::muted(u, "Only whitelisted players can join"))
                .child(ui::switch(u, "whitelist-enabled", on, "Only whitelisted players can join", move |s| set_whitelist(s, id, !on)));
        }
    }
    if !running && p.tab != PTab::Online {
        bar = bar.child(el().grow(1.0)).child(ui::muted(u, "Changes are written to the server files"));
    }
    let mut body = col().w_full().grow(1.0).shrink().min_h(0.0).child(bar).child(ui::divider(u));

    if p.tab != PTab::Online && !proxy {
        let placeholder = if p.tab == PTab::Bans && p.ban_ip { "IP address" } else { "Player name" };
        let mut form = row().w_full().px(20.0).py(10.0).gap(8.0).center_y().child(
            ui::input_submit(u, "player-name", &p.name, placeholder, |s| Some(&mut s.players_ui.name), add_entry).w(220.0),
        );
        if p.tab == PTab::Bans {
            let ip = p.ban_ip;
            form = form
                .child(ui::input(u, "ban-reason", &p.reason, "Reason (optional)", |s| Some(&mut s.players_ui.reason)).grow(1.0))
                .child(ui::checkbox(u, "ban-ip", ip, "IP ban", move |s| s.players_ui.ban_ip = !ip));
        }
        let label = match p.tab {
            PTab::Ops => "Make operator",
            PTab::Whitelist => "Add",
            _ => "Ban",
        };
        form = form.child(ui::button(u, "player-add", label, Kind::Primary, !p.name.text.trim().is_empty(), add_entry));
        if let Some(d) = data {
            // Players who have joined before, as suggestions.
            let typed = p.name.text.trim().to_lowercase();
            let mut known: Vec<&str> = d.known.iter().map(|k| k.name.as_str()).filter(|n| typed.is_empty() || n.to_lowercase().starts_with(&typed)).take(6).collect();
            known.retain(|n| !n.eq_ignore_ascii_case(&typed));
            if !known.is_empty() {
                let mut chips = row().gap(6.0).center_y().child(ui::muted(u, "Known:"));
                for n in known {
                    let name = n.to_string();
                    chips = chips.child(ui::small_button(u, format!("known-{n}"), n, Kind::Ghost, true, move |s| s.players_ui.name = TextEdit::new(&name)));
                }
                body = body.child(form).child(row().px(20.0).pb(8.0).child(chips));
            } else {
                body = body.child(form);
            }
        } else {
            body = body.child(form);
        }
        body = body.child(ui::divider(u));
    }

    let mut list = col().w_full();
    match p.tab {
        PTab::Online => {
            if !running {
                list = list.child(ui::empty(u, "Start the server to see who is online"));
            } else if online.is_empty() {
                list = list.child(ui::empty(u, "Nobody is online"));
            }
            for name in &online {
                let n = name.clone();
                let mut r = row().key(format!("online-{name}")).w_full().h(48.0).px(20.0).gap(12.0).center_y().child(avatar(u, name)).child(ui::label(u, name.clone()).grow(1.0));
                if is_op(name) {
                    r = r.child(rune::text("OP").font(u.k.ty.text_xsmall_medium).color(u.p.accent));
                }
                if !proxy {
                    let op = is_op(name);
                    let n1 = n.clone();
                    let n2 = n.clone();
                    r = r
                        .child(ui::small_button(u, format!("op-{name}"), if op { "Remove operator" } else { "Make operator" }, Kind::Ghost, true, move |s| {
                            change(s, id, ListKind::Ops, !op, n1.clone(), None)
                        }))
                        .child(ui::small_button(u, format!("kick-{name}"), "Kick", Kind::Ghost, true, move |s| action(s, id, n2.clone(), PlayerAction::Kick { reason: None })));
                    let mut entries: Vec<ui::Entry> = ["survival", "creative", "adventure", "spectator"]
                        .into_iter()
                        .map(|mode| {
                            let n = n.clone();
                            let mut label = mode.to_string();
                            label[..1].make_ascii_uppercase();
                            ui::item(label, move |s| action(s, id, n.clone(), PlayerAction::Gamemode { mode: mode.into() }))
                        })
                        .collect();
                    entries.push(ui::Entry::Separator);
                    let wl = whitelisted(name);
                    let n3 = n.clone();
                    entries.push(ui::item(if wl { "Remove from whitelist" } else { "Add to whitelist" }, move |s| change(s, id, ListKind::Whitelist, !wl, n3.clone(), None)));
                    entries.push(ui::Entry::Separator);
                    let n4 = n.clone();
                    entries.push(ui::danger_item("Ban", true, move |s| ban(s, id, n4.clone())));
                    r = r.child(ui::menu(u, s, layer, &format!("player-menu-{name}"), "More", entries));
                }
                list = list.child(r).child(ui::divider(u));
            }
        }
        tab => {
            let rows: Vec<(ListEntry, ListKind)> = match (tab, data) {
                (_, None) => Vec::new(),
                (PTab::Ops, Some(d)) => d.ops.iter().map(|e| (e.clone(), ListKind::Ops)).collect(),
                (PTab::Whitelist, Some(d)) => d.whitelist.iter().map(|e| (e.clone(), ListKind::Whitelist)).collect(),
                (_, Some(d)) => d.banned.iter().map(|e| (e.clone(), ListKind::BannedPlayers)).chain(d.banned_ips.iter().map(|e| (e.clone(), ListKind::BannedIps))).collect(),
            };
            if data.is_none() {
                list = list.child(ui::empty(u, "Loading..."));
            } else if rows.is_empty() {
                list = list.child(ui::empty(
                    u,
                    match tab {
                        PTab::Ops => "No operators",
                        PTab::Whitelist => "The whitelist is empty",
                        _ => "Nobody is banned",
                    },
                ));
            }
            for (i, (e, kind)) in rows.into_iter().enumerate() {
                let who = e.name.clone().or(e.ip.clone()).unwrap_or_else(|| "?".into());
                let detail = match kind {
                    ListKind::Ops => format!("Level {}", e.level.unwrap_or(4)),
                    ListKind::Whitelist => e.uuid.clone().unwrap_or_default(),
                    ListKind::BannedIps | ListKind::BannedPlayers => {
                        let mut d = if kind == ListKind::BannedIps { "IP ban".to_string() } else { "Banned".to_string() };
                        if let Some(r) = &e.reason {
                            d.push_str(&format!(" · {r}"));
                        }
                        if let Some(c) = &e.created {
                            d.push_str(&format!(" · {c}"));
                        }
                        d
                    }
                };
                let key = who.clone();
                let mut r = row()
                    .key(format!("entry-{i}"))
                    .w_full()
                    .min_h(48.0)
                    .px(20.0)
                    .py(6.0)
                    .gap(12.0)
                    .center_y()
                    .child(avatar(u, &who))
                    .child(col().grow(1.0).shrink().gap(1.0).child(ui::label(u, who.clone())).child(ui::muted(u, detail)));
                if online.iter().any(|o| Some(o.as_str()) == e.name.as_deref()) {
                    r = r.child(rune::text("online").font(u.small()).color(u.p.ok));
                }
                r = r.child(ui::small_button(u, format!("entry-{i}-remove"), if matches!(kind, ListKind::BannedIps | ListKind::BannedPlayers) { "Unban" } else { "Remove" }, Kind::Ghost, true, move |s| {
                    change(s, id, kind, false, key.clone(), None)
                }));
                list = list.child(r).child(ui::divider(u));
            }
        }
    }
    body.child(list.scroll(ScrollSpec { stick_bottom: false }).grow(1.0).shrink().min_h(0.0))
}
