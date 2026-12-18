//! A proxy's network: which servers it routes to, forwarding, and the port.

use crate::app::State;
use crate::ui::{self, Kind, Ui};
use knife_core::{ForwardingMode, NetworkMember, NetworkSettings, NetworkView, ServerConfig, ServerId, ServerKind};
use rune::{col, el, row, El, ScrollSpec, TextEdit};

pub struct MemberRow {
    pub name: TextEdit,
    pub server_id: Option<ServerId>,
    pub address: Option<String>,
}

pub struct NetworkUi {
    pub id: ServerId,
    pub view: NetworkView,
    pub members: Vec<MemberRow>,
    pub forwarding: ForwardingMode,
    pub manage_backends: bool,
    pub port: TextEdit,
    pub saving: bool,
    pub warnings: Vec<String>,
    pub secret: Option<String>,
    pub ext_name: TextEdit,
    pub ext_address: TextEdit,
}

impl NetworkUi {
    fn settings(&self) -> NetworkSettings {
        NetworkSettings {
            members: self.members.iter().map(|m| NetworkMember { name: m.name.text.trim().to_string(), server_id: m.server_id, address: m.address.clone() }).collect(),
            forwarding: self.forwarding,
            manage_backends: self.manage_backends,
        }
    }

    pub fn dirty(&self) -> bool {
        let (a, b) = (self.settings(), &self.view.settings);
        a.forwarding != b.forwarding
            || a.manage_backends != b.manage_backends
            || a.members.len() != b.members.len()
            || a.members.iter().zip(&b.members).any(|(x, y)| x.name != y.name || x.server_id != y.server_id || x.address != y.address)
    }

    fn slug(&self, name: &str) -> String {
        let s: String = name.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '-' }).collect();
        let s = s.trim_matches('-').to_string();
        let base = if s.is_empty() { "server".to_string() } else { s };
        let mut out = base.clone();
        let mut n = 2;
        while self.members.iter().any(|m| m.name.text == out) {
            out = format!("{base}-{n}");
            n += 1;
        }
        out
    }
}

pub fn load(s: &mut State, id: ServerId) {
    s.call(move |k| k.network(id), move |s, v| {
        if s.selected != Some(id) {
            return;
        }
        let warnings = s.network_ui.as_ref().filter(|n| n.id == id).map(|n| n.warnings.clone()).unwrap_or_default();
        s.network_ui = Some(NetworkUi {
            id,
            members: v.settings.members.iter().map(|m| MemberRow { name: TextEdit::new(&m.name), server_id: m.server_id, address: m.address.clone() }).collect(),
            forwarding: v.settings.forwarding,
            manage_backends: v.settings.manage_backends,
            port: TextEdit::new(v.port.map(|p| p.to_string()).unwrap_or_default()),
            saving: false,
            warnings,
            secret: None,
            ext_name: TextEdit::new(""),
            ext_address: TextEdit::new(""),
            view: v,
        });
    });
}

fn net(s: &mut State) -> Option<&mut NetworkUi> {
    s.network_ui.as_mut()
}

fn apply(s: &mut State) {
    let Some(n) = s.network_ui.as_mut() else { return };
    let (id, settings) = (n.id, n.settings());
    n.saving = true;
    let members: Vec<ServerId> = settings.members.iter().filter_map(|m| m.server_id).collect();
    s.call(move |k| k.set_network(id, settings), move |s, warnings| {
        let running = members.iter().chain([&id]).any(|m| s.status(*m) == knife_core::instance::Status::Running);
        s.success(if running { "Network saved. Restart the proxy and its servers to apply." } else { "Network saved" });
        if let Some(n) = net(s) {
            n.warnings = warnings;
        }
        load(s, id);
    });
}

fn forwarding_help(mode: ForwardingMode) -> &'static str {
    match mode {
        ForwardingMode::Modern => "Secure forwarding with a shared secret. Requires Paper 1.13+ or a forwarding mod.",
        ForwardingMode::Legacy => "BungeeCord-style forwarding. Works with Spigot and Paper. Keep backends unreachable from the internet.",
        ForwardingMode::None => "Backends see every player as connecting from the proxy, and online mode must stay on for each of them.",
    }
}

pub fn view(s: &State, u: &Ui, layer: &mut Vec<El>, srv: &ServerConfig) -> El {
    let Some(n) = s.network_ui.as_ref().filter(|n| n.id == srv.id) else { return ui::empty(u, "Loading...") };
    let id = srv.id;
    let velocity = srv.kind == ServerKind::Velocity;
    let mut page = col().w_full().max_w(760.0).px(32.0).py(24.0).gap(8.0);

    page = page.child(ui::heading(u, "Servers")).child(ui::muted(u, "In the order players are sent to them. The first is the default."));
    if n.members.is_empty() {
        page = page.child(ui::note(u, u.p.muted, "Add servers to route players through this proxy."));
    }
    let count = n.members.len();
    for (i, m) in n.members.iter().enumerate() {
        let v = n.view.members.iter().find(|v| v.server_id == m.server_id && (v.name == m.name.text || m.server_id.is_some()));
        let what = match (m.server_id, v) {
            (Some(sid), _) => match s.server_by(sid) {
                Some(x) => format!("{} · {} {}", x.name, x.kind.name(), x.version),
                None => "Server was removed".into(),
            },
            (None, _) => m.address.clone().unwrap_or_default(),
        };
        let address = v.map(|v| v.address.clone()).unwrap_or_default();
        let mut r = row()
            .key(format!("member-{i}"))
            .w_full()
            .py(6.0)
            .gap(10.0)
            .center_y()
            .child(ui::input(u, format!("member-{i}-name"), &m.name, "name", move |s| s.network_ui.as_mut().and_then(|n| n.members.get_mut(i)).map(|m| &mut m.name)).w(160.0))
            .child(col().grow(1.0).shrink().gap(1.0).child(ui::label(u, what)).child(ui::muted(u, address)));
        if i == 0 {
            r = r.child(rune::text("Default").font(u.small()).color(u.p.accent));
        }
        r = r
            .child(ui::small_button(u, format!("member-{i}-up"), "Up", Kind::Ghost, i > 0, move |s| {
                if let Some(n) = net(s) {
                    n.members.swap(i, i - 1)
                }
            }))
            .child(ui::small_button(u, format!("member-{i}-down"), "Down", Kind::Ghost, i + 1 < count, move |s| {
                if let Some(n) = net(s) {
                    n.members.swap(i, i + 1)
                }
            }))
            .child(ui::small_button(u, format!("member-{i}-remove"), "Remove", Kind::Ghost, true, move |s| {
                if let Some(n) = net(s) {
                    n.members.remove(i);
                }
            }));
        page = page.child(r);
    }

    let candidates: Vec<(String, String)> = s
        .servers
        .iter()
        .filter(|x| !x.kind.is_proxy() && !n.members.iter().any(|m| m.server_id == Some(x.id)))
        .map(|x| (x.id.to_string(), format!("{} ({} {})", x.name, x.kind.name(), x.version)))
        .collect();
    let mut add = row().w_full().mt(6.0).gap(8.0).center_y();
    if !candidates.is_empty() {
        add = add
            .child(ui::select(u, s, layer, "add-member", &candidates, None, 240.0, |s, v| {
                let Ok(sid) = v.parse::<ServerId>() else { return };
                let Some(name) = s.server_by(sid).map(|x| x.name.clone()) else { return };
                if let Some(n) = net(s) {
                    let slug = n.slug(&name);
                    n.members.push(MemberRow { name: TextEdit::new(&slug), server_id: Some(sid), address: None });
                }
            }))
            .child(ui::muted(u, "or"));
    }
    let can_add = !n.ext_name.text.trim().is_empty() && !n.ext_address.text.trim().is_empty();
    add = add
        .child(ui::input(u, "ext-name", &n.ext_name, "Name", |s| s.network_ui.as_mut().map(|n| &mut n.ext_name)).w(120.0))
        .child(ui::input(u, "ext-address", &n.ext_address, "host:port", |s| s.network_ui.as_mut().map(|n| &mut n.ext_address)).w(160.0))
        .child(ui::small_button(u, "ext-add", "Add address", Kind::Normal, can_add, |s| {
            if let Some(n) = net(s) {
                let slug = n.slug(n.ext_name.text.trim());
                let address = n.ext_address.text.trim().to_string();
                n.members.push(MemberRow { name: TextEdit::new(&slug), server_id: None, address: Some(address) });
                n.ext_name = TextEdit::new("");
                n.ext_address = TextEdit::new("");
            }
        }));
    page = page.child(add);
    if !n.view.external.is_empty() {
        let list: Vec<String> = n.view.external.iter().map(|e| format!("{} ({})", e.name, e.address)).collect();
        page = page.child(ui::muted(u, format!("Kept from the proxy configuration: {}", list.join(", "))));
    }

    page = page.child(ui::divider(u).mt(12.0)).child(ui::heading(u, "Proxy").mt(8.0));
    let modes: Vec<(ForwardingMode, &str)> = if velocity {
        vec![(ForwardingMode::Modern, "Modern"), (ForwardingMode::Legacy, "Legacy"), (ForwardingMode::None, "None")]
    } else {
        vec![(ForwardingMode::Legacy, "Enabled"), (ForwardingMode::None, "Disabled")]
    };
    let labels: Vec<String> = modes.iter().map(|m| m.1.to_string()).collect();
    let cur = modes.iter().position(|m| m.0 == n.forwarding).unwrap_or(0);
    let order: Vec<ForwardingMode> = modes.iter().map(|m| m.0).collect();
    let manage = n.manage_backends;
    page = page
        .child(ui::setting(
            u,
            "Player forwarding",
            Some(forwarding_help(n.forwarding)),
            ui::tabs(u, "forwarding", &labels, cur, move |s, i| {
                if let Some(n) = net(s) {
                    n.forwarding = order[i]
                }
            }),
        ))
        .child(ui::setting(
            u,
            "Configure backend servers",
            Some("Sets online mode, forwarding and binds Knife servers to this computer so they are only reachable through the proxy."),
            ui::switch(u, "manage-backends", manage, "Configure backend servers", move |s| {
                if let Some(n) = net(s) {
                    n.manage_backends = !manage
                }
            }),
        ));
    let saved_port = n.view.port.map(|p| p.to_string()).unwrap_or_default();
    page = page.child(ui::setting(
        u,
        "Proxy port",
        None,
        row()
            .gap(8.0)
            .center_y()
            .child(ui::input(u, "network-port", &n.port, "25577", |s| s.network_ui.as_mut().map(|n| &mut n.port)).w(110.0))
            .child(ui::small_button(u, "network-port-save", "Save", Kind::Normal, n.port.text.trim() != saved_port, move |s| {
                let Some(port) = s.network_ui.as_ref().and_then(|n| n.port.text.trim().parse::<u16>().ok()) else {
                    s.fail(&knife_core::Error::validation("port", "Enter a port between 1 and 65535"));
                    return;
                };
                s.call(move |k| k.set_proxy_port(id, port), move |s, _| load(s, id));
            })),
    ));
    if n.view.has_secret && n.forwarding == ForwardingMode::Modern {
        let shown = n.secret.clone();
        let mut c = row().gap(8.0).center_y();
        if let Some(secret) = &shown {
            let sec = secret.clone();
            c = c.child(ui::label(u, secret.clone()).font(u.mono())).child(ui::small_button_tx(u, "secret-copy", "Copy", Kind::Ghost, true, move |s, tx| {
                tx.copy(sec.clone());
                s.info("Copied the forwarding secret");
            }));
        }
        c = c.child(ui::small_button(u, "secret-toggle", if shown.is_some() { "Hide" } else { "Show" }, Kind::Normal, true, move |s| {
            if s.network_ui.as_ref().is_some_and(|n| n.secret.is_some()) {
                if let Some(n) = net(s) {
                    n.secret = None
                }
                return;
            }
            s.call(move |k| k.forwarding_secret(id), |s, secret| {
                if let Some(n) = net(s) {
                    n.secret = secret
                }
            });
        }));
        page = page.child(ui::setting(u, "Forwarding secret", Some("Backends that are not managed by Knife need this value in their forwarding configuration."), c));
    }
    for w in &n.warnings {
        page = page.child(ui::note(u, u.p.warn, w.clone()));
    }

    let mut main = col().w_full().grow(1.0).shrink().min_h(0.0).child(page.scroll(ScrollSpec { stick_bottom: false }).grow(1.0).shrink().min_h(0.0).w_full());
    if n.dirty() {
        main = main.child(
            row()
                .key("network-bar")
                .w_full()
                .h(52.0)
                .px(20.0)
                .gap(8.0)
                .center_y()
                .fill(u.p.card)
                .child(ui::muted(u, "Unsaved changes").grow(1.0))
                .child(ui::button(u, "network-discard", "Discard", Kind::Ghost, !n.saving, move |s| load(s, id)))
                .child(ui::button(u, "network-apply", if n.saving { "Applying..." } else { "Apply" }, Kind::Primary, !n.saving, apply)),
        );
    }
    main.child(el())
}
