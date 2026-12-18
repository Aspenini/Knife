//! Look and shared widgets. Controls come from `rune-kit`; this module only wraps them in
//! Knife's palette and in the few layouts every page uses.

use crate::app::State;
use knife_core::instance::Status;
use rune::{col, el, hex, row, text, Color, El, TextEdit, TextStyle, Tx};
use rune_kit::{Button, ButtonVariant, Checkbox, ControlSize, Kit, Menu, MenuItem, PaletteSeed, Select, SelectOption, Switch, TextArea, TextInput};
use std::cell::RefCell;

/// Colours Knife adds on top of the kit's.
#[derive(Clone)]
pub struct Palette {
    pub bg: Color,
    pub sidebar: Color,
    pub card: Color,
    pub text: Color,
    pub muted: Color,
    pub faint: Color,
    pub border: Color,
    pub hover: Color,
    pub accent: Color,
    pub ok: Color,
    pub warn: Color,
    pub err: Color,
    /// Fill for the selected row.
    pub subtle: Color,
    /// The "stopped" dot.
    pub idle: Color,
    pub console: Color,
}

/// Everything a view needs to draw.
pub struct Ui {
    pub k: Kit,
    pub p: Palette,
}

fn c(s: &str) -> Color {
    hex(s).expect("valid colour")
}

thread_local! {
    static KITS: RefCell<[Option<Kit>; 2]> = const { RefCell::new([None, None]) };
}

impl Ui {
    pub fn new(dark: bool) -> Ui {
        let k = KITS.with(|kits| {
            kits.borrow_mut()[dark as usize]
                .get_or_insert_with(|| {
                    Kit::from_palette(PaletteSeed {
                        bg: if dark { c("#121215") } else { c("#fbfbfc") },
                        fg: if dark { c("#ececf1") } else { c("#18181b") },
                        accent: if dark { c("#8d7dff") } else { c("#5847e6") },
                    })
                })
                .clone()
        });
        let p = Palette {
            bg: k.c.bg_base,
            sidebar: if dark { c("#0e0e10") } else { c("#f0f0f3") },
            card: if dark { c("#18181c") } else { c("#ffffff") },
            text: k.c.text_base,
            muted: k.c.text_muted,
            faint: k.c.text_faint,
            border: k.c.border_muted,
            hover: k.c.hover,
            accent: if dark { c("#8d7dff") } else { c("#5847e6") },
            ok: if dark { c("#3ecf8e") } else { c("#18a46b") },
            warn: if dark { c("#f2b544") } else { c("#c98a12") },
            err: if dark { c("#f87171") } else { c("#d93f3f") },
            subtle: k.c.text_base.alpha(if dark { 0.09 } else { 0.07 }),
            idle: k.c.text_muted.alpha(0.55),
            console: if dark { c("#0b0b0d") } else { c("#ffffff") },
        };
        Ui { k, p }
    }

    #[allow(clippy::misnamed_getters)]
    pub fn body(&self) -> TextStyle {
        self.k.ty.ui
    }
    pub fn strong(&self) -> TextStyle {
        self.k.ty.ui_medium
    }
    pub fn small(&self) -> TextStyle {
        self.k.ty.small
    }
    pub fn mono(&self) -> TextStyle {
        self.k.ty.mono
    }
    pub fn heading(&self) -> TextStyle {
        rune::tok::type_::TITLE
    }
}

pub fn status_color(p: &Palette, status: Status) -> Color {
    match status {
        Status::Running => p.ok,
        Status::Starting | Status::Stopping => p.warn,
        Status::Crashed => p.err,
        Status::Stopped => p.idle,
    }
}

pub fn status_label(status: Status) -> &'static str {
    match status {
        Status::Stopped => "Stopped",
        Status::Starting => "Starting",
        Status::Running => "Running",
        Status::Stopping => "Stopping",
        Status::Crashed => "Crashed",
    }
}

pub fn dot(color: Color) -> El {
    el().size(8.0, 8.0).radius(4.0).fill(color)
}

// ---- text ---------------------------------------------------------------------------

pub fn label(u: &Ui, s: impl Into<String>) -> El {
    text(s.into()).font(u.body()).color(u.p.text)
}

pub fn strong(u: &Ui, s: impl Into<String>) -> El {
    text(s.into()).font(u.strong()).color(u.p.text)
}

pub fn muted(u: &Ui, s: impl Into<String>) -> El {
    text(s.into()).font(u.small()).color(u.p.muted).wrap()
}

pub fn heading(u: &Ui, s: impl Into<String>) -> El {
    text(s.into()).font(u.heading()).color(u.p.text)
}

/// Upper-case caption above a group.
pub fn caption(u: &Ui, s: &str) -> El {
    text(s.to_uppercase()).font(u.k.ty.text_xsmall_medium).color(u.p.faint)
}

/// A message centred in the available space.
pub fn empty(u: &Ui, msg: impl Into<String>) -> El {
    col().grow(1.0).w_full().min_h(120.0).center().child(text(msg.into()).font(u.body()).color(u.p.muted))
}

/// A tinted note (info, warning or error).
pub fn note(u: &Ui, tint: Color, msg: impl Into<String>) -> El {
    row().w_full().px(12.0).py(9.0).radius(6.0).fill(tint.alpha(0.10)).child(text(msg.into()).font(u.small()).color(if tint == u.p.muted { u.p.muted } else { u.p.text }).wrap().grow(1.0).shrink())
}

pub fn divider(u: &Ui) -> El {
    el().w_full().h(1.0).fill(u.p.border)
}

/// A label and help text on the left, the control on the right.
pub fn setting(u: &Ui, title: &str, help: Option<&str>, control: El) -> El {
    let mut left = col().grow(1.0).shrink().min_w(0.0).gap(2.0).child(label(u, title));
    if let Some(h) = help {
        left = left.child(muted(u, h));
    }
    row().w_full().min_h(44.0).py(8.0).gap(16.0).center_y().child(left).child(row().gap(8.0).center_y().child(control))
}

/// Like [`setting`] with the control below, full width.
pub fn setting_stacked(u: &Ui, title: &str, help: Option<&str>, control: El) -> El {
    let mut c = col().w_full().py(8.0).gap(6.0).child(label(u, title));
    if let Some(h) = help {
        c = c.child(muted(u, h));
    }
    c.child(control)
}

/// A dialog sized to its content, with a padded body that scrolls when it is too tall.
pub fn dialog(key: &str, title: impl Into<String>) -> rune_kit::Dialog {
    rune_kit::Dialog::new(key, title).fit().body_padded(true).body_scrollable(true)
}

/// [`dialog`] for a question that needs an answer.
pub fn alert(key: &str, title: impl Into<String>) -> rune_kit::Dialog {
    rune_kit::Dialog::alert(key, title).fit().body_padded(true).body_scrollable(true)
}

// ---- buttons ------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Normal,
    Primary,
    Danger,
    Ghost,
}

fn build_button(u: &Ui, key: String, label: &str, kind: Kind, small: bool, enabled: bool, f: impl Fn(&mut State, &mut Tx) + 'static) -> El {
    let variant = match kind {
        Kind::Normal => ButtonVariant::Outline,
        Kind::Primary => ButtonVariant::Contrast,
        Kind::Danger => ButtonVariant::Danger,
        Kind::Ghost => ButtonVariant::Ghost,
    };
    let mut b = Button::new(label).variant(variant).disabled(!enabled);
    if small {
        b = b.control_size(ControlSize::Small);
    }
    if enabled {
        b = b.on_press(move |s: &mut State, tx: &mut Tx| f(s, tx));
    }
    let e = b.build(&u.k).key(key);
    if kind == Kind::Primary && enabled {
        e.fill(u.p.accent)
    } else {
        e
    }
}

pub fn button(u: &Ui, key: impl Into<String>, label: &str, kind: Kind, enabled: bool, f: impl Fn(&mut State) + 'static) -> El {
    build_button(u, key.into(), label, kind, false, enabled, move |s, _| f(s))
}

pub fn button_tx(u: &Ui, key: impl Into<String>, label: &str, kind: Kind, enabled: bool, f: impl Fn(&mut State, &mut Tx) + 'static) -> El {
    build_button(u, key.into(), label, kind, false, enabled, f)
}

/// A smaller button for rows and toolbars.
pub fn small_button(u: &Ui, key: impl Into<String>, label: &str, kind: Kind, enabled: bool, f: impl Fn(&mut State) + 'static) -> El {
    build_button(u, key.into(), label, kind, true, enabled, move |s, _| f(s))
}

pub fn small_button_tx(u: &Ui, key: impl Into<String>, label: &str, kind: Kind, enabled: bool, f: impl Fn(&mut State, &mut Tx) + 'static) -> El {
    build_button(u, key.into(), label, kind, true, enabled, f)
}

// ---- inputs -------------------------------------------------------------------------

/// A text input. `lens` says where its [`TextEdit`] lives in the state.
pub fn input(u: &Ui, key: impl Into<String>, edit: &TextEdit, placeholder: &str, lens: impl for<'a> Fn(&'a mut State) -> Option<&'a mut TextEdit> + 'static) -> El {
    TextInput::new(edit).placeholder(placeholder).on_edit_opt(lens).build(&u.k).key(key.into())
}

pub fn input_submit(
    u: &Ui,
    key: impl Into<String>,
    edit: &TextEdit,
    placeholder: &str,
    lens: impl for<'a> Fn(&'a mut State) -> Option<&'a mut TextEdit> + 'static,
    submit: impl Fn(&mut State) + 'static,
) -> El {
    TextInput::new(edit)
        .placeholder(placeholder)
        .on_edit_opt(lens)
        .on_submit(move |s: &mut State, _| submit(s))
        .build(&u.k)
        .key(key.into())
}

pub fn text_area(u: &Ui, key: impl Into<String>, edit: &TextEdit, lens: impl for<'a> Fn(&'a mut State) -> Option<&'a mut TextEdit> + 'static) -> El {
    TextArea::new(edit).return_inserts_newline(true).on_edit_opt(lens).build(&u.k).key(key.into())
}

pub fn switch(u: &Ui, key: impl Into<String>, on: bool, name: &str, f: impl Fn(&mut State) + 'static) -> El {
    Switch::new(on).label(name).hide_label().on_toggle(move |s: &mut State| f(s)).build(&u.k).key(key.into())
}

pub fn checkbox(u: &Ui, key: impl Into<String>, on: bool, name: &str, f: impl Fn(&mut State) + 'static) -> El {
    Checkbox::new(on).label(name).on_toggle(move |s: &mut State| f(s)).build(&u.k).key(key.into())
}

/// A checkbox without visible text; `name` is read by screen readers.
pub fn check(u: &Ui, key: impl Into<String>, on: bool, name: &str, f: impl Fn(&mut State) + 'static) -> El {
    Checkbox::new(on).label(name).hide_label().on_toggle(move |s: &mut State| f(s)).build(&u.k).key(key.into())
}

/// A drop-down. `options` are (value, label); `choose` gets the value.
#[allow(clippy::too_many_arguments)]
pub fn select(
    u: &Ui,
    s: &State,
    layer: &mut Vec<El>,
    key: &str,
    options: &[(String, String)],
    current: Option<&str>,
    width: f32,
    choose: impl Fn(&mut State, &str) + Clone + 'static,
) -> El {
    let k1 = key.to_string();
    Select::options(key, options.iter().map(|(v, l)| SelectOption::new(v.clone(), l.clone())))
        .current(current)
        .placeholder("Select")
        .width(width)
        .open(s.open.as_deref() == Some(key))
        .on_toggle(move |s: &mut State| s.toggle_popup(&k1))
        .on_close(|s: &mut State| s.open = None)
        .on_choose(move |s: &mut State, v: &str, _| {
            s.open = None;
            choose(s, v)
        })
        .build(&u.k, layer)
}

pub fn opts<I, A, B>(items: I) -> Vec<(String, String)>
where
    I: IntoIterator<Item = (A, B)>,
    A: Into<String>,
    B: Into<String>,
{
    items.into_iter().map(|(a, b)| (a.into(), b.into())).collect()
}

/// One entry of a [`menu`].
pub enum Entry {
    Item { label: String, danger: bool, enabled: bool, action: Box<dyn Fn(&mut State, &mut Tx)> },
    Separator,
}

pub fn item(label: impl Into<String>, action: impl Fn(&mut State) + 'static) -> Entry {
    Entry::Item { label: label.into(), danger: false, enabled: true, action: Box::new(move |s, _| action(s)) }
}

pub fn item_if(label: impl Into<String>, enabled: bool, action: impl Fn(&mut State) + 'static) -> Entry {
    Entry::Item { label: label.into(), danger: false, enabled, action: Box::new(move |s, _| action(s)) }
}

pub fn item_tx_if(label: impl Into<String>, enabled: bool, action: impl Fn(&mut State, &mut Tx) + 'static) -> Entry {
    Entry::Item { label: label.into(), danger: false, enabled, action: Box::new(action) }
}

pub fn danger_item(label: impl Into<String>, enabled: bool, action: impl Fn(&mut State) + 'static) -> Entry {
    Entry::Item { label: label.into(), danger: true, enabled, action: Box::new(move |s, _| action(s)) }
}

fn fill_menu(mut m: Menu, entries: Vec<Entry>) -> Menu {
    for e in entries {
        m = match e {
            Entry::Separator => m.separator(),
            Entry::Item { label, danger, enabled, action } => {
                let action: std::rc::Rc<dyn Fn(&mut State, &mut Tx)> = action.into();
                m.item(MenuItem::new(label).danger(danger).aria_disabled(!enabled).on_select_tx(move |s: &mut State, tx: &mut Tx| {
                    s.open = None;
                    if enabled {
                        action(s, tx)
                    }
                }))
            }
        }
    }
    m
}

/// Open a file or folder with the system's default app.
pub fn open_path(s: &mut State, tx: &mut Tx, path: &std::path::Path) {
    if let Err(e) = tx.open_path(path) {
        s.fail(&knife_core::Error::other(e.to_string()))
    }
}

/// Show a file or folder in the system's file manager.
pub fn reveal_path(s: &mut State, tx: &mut Tx, path: &std::path::Path) {
    if let Err(e) = tx.reveal_path(path) {
        s.fail(&knife_core::Error::other(e.to_string()))
    }
}

/// A button that opens a menu.
pub fn menu(u: &Ui, s: &State, layer: &mut Vec<El>, key: &str, label: &str, entries: Vec<Entry>) -> El {
    let open = s.open.as_deref() == Some(key);
    let k1 = key.to_string();
    let trigger = Button::new(label)
        .variant(ButtonVariant::Ghost)
        .control_size(ControlSize::Small)
        .expanded(open)
        .on_press(move |s: &mut State| s.toggle_popup(&k1))
        .build(&u.k)
        .key(format!("{key}-button"));
    fill_menu(Menu::new(key).trigger(trigger).open(open).on_close(|s: &mut State| s.open = None), entries).build(&u.k, layer)
}

/// A right-click menu on `target`.
pub fn context_menu(u: &Ui, s: &State, layer: &mut Vec<El>, key: &str, target: El, entries: Vec<Entry>) -> El {
    let open = s.open.as_deref() == Some(key);
    let k1 = key.to_string();
    let target = target.on_secondary_press(move |s: &mut State, p, _| {
        s.open = Some(k1.clone());
        s.menu_at = Some(p);
    });
    let point = if open { s.menu_at } else { None };
    fill_menu(rune_kit::context_menu(key, target, point).open(open).on_close(|s: &mut State| s.open = None), entries).build(&u.k, layer)
}

/// A row of tabs; `pick` gets the index.
pub fn tabs(u: &Ui, key: &str, labels: &[String], current: usize, pick: impl Fn(&mut State, usize) + Clone + 'static) -> El {
    rune_kit::SegmentedControl::new(labels, Some(current))
        .key(key)
        .fit()
        .on_pick(move |s: &mut State, i, _| pick(s, i))
        .build(&u.k)
}

/// A thin progress bar; `None` draws an indeterminate one.
pub fn progress(u: &Ui, value: Option<f64>) -> El {
    rune_kit::Progress::new(value.map(|v| v.clamp(0.0, 1.0) as f32)).build(&u.k)
}

// ---- formatting ---------------------------------------------------------------------

pub fn bytes(n: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1024.0 && i < UNITS.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 { format!("{n} B") } else { format!("{v:.1} {}", UNITS[i]) }
}

pub fn memory(mb: u32) -> String {
    if mb >= 1024 && mb.is_multiple_of(512) {
        let g = mb as f64 / 1024.0;
        if g.fract() == 0.0 { format!("{g:.0} GB") } else { format!("{g:.1} GB") }
    } else {
        format!("{mb} MB")
    }
}

pub fn uptime(since: chrono::DateTime<chrono::Utc>) -> String {
    let s = (chrono::Utc::now() - since).num_seconds().max(0);
    match s {
        0..60 => format!("{s}s"),
        60..3600 => format!("{}m {}s", s / 60, s % 60),
        _ => format!("{}h {}m", s / 3600, (s % 3600) / 60),
    }
}

/// "3 minutes ago", "yesterday", "12 Mar 2026".
pub fn relative(t: chrono::DateTime<chrono::Utc>) -> String {
    let s = (chrono::Utc::now() - t).num_seconds();
    match s {
        i64::MIN..60 => "just now".into(),
        60..3600 => plural(s / 60, "minute"),
        3600..86400 => plural(s / 3600, "hour"),
        86400..172800 => "yesterday".into(),
        172800..2_592_000 => plural(s / 86400, "day"),
        _ => t.with_timezone(&chrono::Local).format("%-d %b %Y").to_string(),
    }
}

fn plural(n: i64, unit: &str) -> String {
    format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" })
}

pub fn local_time(t: chrono::DateTime<chrono::Utc>) -> String {
    t.with_timezone(&chrono::Local).format("%-d %b %Y, %H:%M").to_string()
}

/// Split a command line into arguments, keeping "quoted parts" together.
pub fn split_args(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut any = false;
    for ch in s.chars() {
        match ch {
            '"' => {
                quoted = !quoted;
                any = true;
            }
            c if c.is_whitespace() && !quoted => {
                if any {
                    out.push(std::mem::take(&mut cur));
                    any = false;
                }
            }
            c => {
                cur.push(c);
                any = true;
            }
        }
    }
    if any {
        out.push(cur);
    }
    out
}

pub fn join_args(args: &[String]) -> String {
    args.iter().map(|a| if a.contains(char::is_whitespace) { format!("\"{a}\"") } else { a.clone() }).collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn args_round_trip() {
        let a = split_args(r#"-Dx=1  "-Dpath=C:\My Files" --nogui"#);
        assert_eq!(a, vec!["-Dx=1", r"-Dpath=C:\My Files", "--nogui"]);
        assert_eq!(split_args(&join_args(&a)), a);
        assert!(split_args("   ").is_empty());
    }

    #[test]
    fn sizes() {
        assert_eq!(bytes(512), "512 B");
        assert_eq!(bytes(1536), "1.5 KB");
        assert_eq!(memory(4096), "4 GB");
        assert_eq!(memory(1536), "1.5 GB");
        assert_eq!(memory(700), "700 MB");
    }
}
