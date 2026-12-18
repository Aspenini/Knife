//! The console: the server's output, search, quick commands and the command line.

use crate::app::{State, Tab, CONSOLE_SHOW};
use crate::ui::{self, Kind, Ui};
use knife_core::console::strip_ansi;
use knife_core::events::ConsoleLine;
use knife_core::instance::Status;
use knife_core::{ServerConfig, ServerId, ServerKind};
use rune::{col, row, text, Color, El, Key, ScrollSpec, TextEdit};
use rune_kit::TextInput;
use std::collections::HashMap;

pub struct ConsoleUi {
    pub command: TextEdit,
    pub search: TextEdit,
    pub search_open: bool,
    /// Sent commands per server, oldest first.
    pub history: HashMap<ServerId, Vec<String>>,
    /// Position while stepping through the history with Up and Down.
    pub hist: Option<usize>,
    pub draft: String,
}

impl Default for ConsoleUi {
    fn default() -> Self {
        ConsoleUi { command: TextEdit::new(""), search: TextEdit::new(""), search_open: false, history: HashMap::new(), hist: None, draft: String::new() }
    }
}

impl ConsoleUi {
    pub fn reset(&mut self) {
        self.command = TextEdit::new("");
        self.search = TextEdit::new("");
        self.search_open = false;
        self.hist = None;
    }
}

pub fn send(s: &mut State) {
    let Some(id) = s.selected else { return };
    let cmd = s.console_ui.command.text.trim().to_string();
    if cmd.is_empty() {
        return;
    }
    let h = s.console_ui.history.entry(id).or_default();
    if h.last() != Some(&cmd) {
        h.push(cmd.clone());
    }
    if h.len() > 200 {
        h.remove(0);
    }
    s.console_ui.hist = None;
    s.console_ui.command = TextEdit::new("");
    s.send_command(id, cmd);
}

/// Up and Down step through the history.
fn history_key(s: &mut State, key: &Key) -> bool {
    let Some(id) = s.selected else { return false };
    let ui = &mut s.console_ui;
    let h = ui.history.get(&id).cloned().unwrap_or_default();
    match key {
        Key::Up if !h.is_empty() => {
            let i = match ui.hist {
                None => {
                    ui.draft = ui.command.text.clone();
                    h.len() - 1
                }
                Some(i) => i.saturating_sub(1),
            };
            ui.hist = Some(i);
            ui.command = TextEdit::new(&h[i]);
            true
        }
        Key::Down => match ui.hist {
            None => false,
            Some(i) if i + 1 >= h.len() => {
                ui.hist = None;
                ui.command = TextEdit::new(ui.draft.clone());
                true
            }
            Some(i) => {
                ui.hist = Some(i + 1);
                ui.command = TextEdit::new(&h[i + 1]);
                true
            }
        },
        _ => false,
    }
}

fn line_color(u: &Ui, line: &ConsoleLine, plain: &str) -> Color {
    if line.system {
        return u.p.accent;
    }
    let head = plain.get(..plain.len().min(80)).unwrap_or(plain);
    if head.contains("ERROR") || head.contains("SEVERE") || head.contains("FATAL") || plain.contains("Exception") || plain.starts_with("\tat ") {
        u.p.err
    } else if head.contains("WARN") {
        u.p.warn
    } else {
        u.p.text
    }
}

fn quick_commands(kind: ServerKind) -> Vec<Option<(&'static str, &'static str)>> {
    match kind {
        ServerKind::Velocity => vec![Some(("List players", "glist all")), Some(("Reload configuration", "velocity reload"))],
        k if k.is_proxy() => vec![Some(("List players", "glist")), Some(("Reload configuration", "greload"))],
        _ => vec![
            Some(("Save worlds", "save-all")),
            Some(("List players", "list")),
            None,
            Some(("Set time to day", "time set day")),
            Some(("Set time to night", "time set night")),
            Some(("Clear weather", "weather clear")),
            Some(("Start rain", "weather rain")),
            None,
            Some(("Difficulty: Peaceful", "difficulty peaceful")),
            Some(("Difficulty: Normal", "difficulty normal")),
            Some(("Difficulty: Hard", "difficulty hard")),
        ],
    }
}

pub fn view(s: &State, u: &Ui, layer: &mut Vec<El>, srv: &ServerConfig) -> El {
    let id = srv.id;
    let status = s.status(id);
    let lines = s.console.get(&id).map(Vec::as_slice).unwrap_or(&[]);
    let query = s.console_ui.search.text.trim().to_lowercase();
    let searching = s.console_ui.search_open && !query.is_empty();

    let mut body = col().w_full().grow(1.0).shrink().min_h(0.0);

    // Why the server crashed, when Knife could tell.
    if status == Status::Crashed {
        if let Some(d) = s.runtimes.get(&id).and_then(|r| r.last_exit.as_ref()).and_then(|e| e.diagnosis.as_ref()) {
            let mut actions = row().gap(8.0).center_y();
            if ["java_version", "memory_reserve", "out_of_memory", "port_in_use", "missing_jar"].contains(&d.code.as_str()) {
                actions = actions.child(ui::small_button(u, "diagnosis-settings", "Open settings", Kind::Normal, true, |s| s.set_tab(Tab::Settings)));
            }
            actions = actions.child(ui::small_button(u, "start-again", "Start again", Kind::Primary, true, move |s| s.start(id)));
            body = body.child(
                row()
                    .key("diagnosis")
                    .w_full()
                    .px(20.0)
                    .py(12.0)
                    .gap(12.0)
                    .center_y()
                    .fill(u.p.err.alpha(0.08))
                    .child(col().grow(1.0).shrink().gap(2.0).child(ui::strong(u, d.title.clone())).child(ui::muted(u, d.hint.clone())))
                    .child(actions),
            );
        }
    }

    // Toolbar: search, quick commands, clear.
    let mut bar = row().w_full().h(44.0).px(16.0).gap(8.0).center_y();
    if s.console_ui.search_open {
        let found = if searching { lines.iter().filter(|l| strip_ansi(&l.text).to_lowercase().contains(&query)).count() } else { 0 };
        bar = bar
            .child(
                TextInput::new(&s.console_ui.search)
                    .placeholder("Search the console")
                    .width(Some(260.0))
                    .on_edit(|s: &mut State| &mut s.console_ui.search)
                    .build(&u.k)
                    .key("console-search"),
            )
            .child(ui::muted(u, if searching { format!("{found} matching line{}", if found == 1 { "" } else { "s" }) } else { String::new() }))
            .child(ui::small_button(u, "search-close", "Close", Kind::Ghost, true, |s| {
                s.console_ui.search_open = false;
                s.console_ui.search = TextEdit::new("");
            }));
    } else {
        bar = bar.child(ui::small_button(u, "search-open", "Search", Kind::Ghost, true, |s| s.console_ui.search_open = true));
    }
    bar = bar.child(rune::el().grow(1.0));
    let running = matches!(status, Status::Running | Status::Starting);
    let entries = quick_commands(srv.kind)
        .into_iter()
        .map(|q| match q {
            None => ui::Entry::Separator,
            Some((label, cmd)) => ui::item_if(label, running, move |s| s.send_command(id, cmd.to_string())),
        })
        .collect();
    bar = bar
        .child(ui::menu(u, s, layer, "quick", "Quick commands", entries))
        .child(ui::small_button(u, "clear-console", "Clear", Kind::Ghost, !lines.is_empty(), move |s| {
            s.knife.clear_console(id);
        }));
    body = body.child(bar);

    // The log.
    let shown: Vec<&ConsoleLine> = if searching {
        let mut m: Vec<&ConsoleLine> = lines.iter().filter(|l| strip_ansi(&l.text).to_lowercase().contains(&query)).collect();
        let n = m.len();
        m.drain(..n.saturating_sub(CONSOLE_SHOW));
        m
    } else {
        lines[lines.len().saturating_sub(CONSOLE_SHOW)..].iter().collect()
    };
    let mono = u.mono();
    let mut log = col().key(format!("console-{id}")).w_full().gap(1.0).padding(12.0);
    if shown.is_empty() {
        let msg = if searching {
            "No matching lines"
        } else if status == Status::Stopped {
            "No output yet. Start the server to see its console."
        } else {
            "Waiting for output..."
        };
        log = log.child(text(msg).font(u.body()).color(u.p.muted));
    }
    for line in shown {
        let plain = strip_ansi(&line.text);
        let color = line_color(u, line, &plain);
        log = log.child(text(plain).font(mono).color(color).w_full());
    }
    let spec = if searching { ScrollSpec { stick_bottom: false } } else { ScrollSpec::stick_bottom() };

    let input = TextInput::new(&s.console_ui.command)
        .placeholder(if running { "Type a command, e.g. say hello" } else { "Start the server to send commands" })
        .on_edit(|s: &mut State| &mut s.console_ui.command)
        .on_submit(|s: &mut State, _| send(s))
        .on_key(|s: &mut State, ev, _| history_key(s, &ev.key))
        .build(&u.k)
        .key("command")
        .grow(1.0);

    body.child(
        col()
            .grow(1.0)
            .shrink()
            .min_h(0.0)
            .mx(16.0)
            .mb(16.0)
            .gap(8.0)
            .child(log.scroll(spec).grow(1.0).shrink().min_h(0.0).radius(8.0).fill(u.p.console))
            .child(row().w_full().gap(8.0).center_y().child(input).child(ui::button(u, "send", "Send", Kind::Normal, running, send))),
    )
}
