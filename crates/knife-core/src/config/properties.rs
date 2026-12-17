//! A Java `.properties` document that preserves comments, ordering and any
//! entry it does not touch, byte for byte.

use std::collections::BTreeMap;

#[derive(Debug, Clone)]
enum Line {
    /// Comment, blank line, or anything we do not interpret.
    Raw(String),
    Entry { key: String, value: String, raw: Option<String> },
}

#[derive(Debug, Clone, Default)]
pub struct Properties {
    lines: Vec<Line>,
    newline: &'static str,
}

fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some('f') => out.push('\u{c}'),
            Some('u') => {
                let hex: String = chars.by_ref().take(4).collect();
                match u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                    Some(ch) => out.push(ch),
                    None => {
                        out.push_str("\\u");
                        out.push_str(&hex);
                    }
                }
            }
            Some(other) => out.push(other),
            None => {}
        }
    }
    out
}

fn escape(s: &str, is_key: bool) -> String {
    let mut out = String::with_capacity(s.len());
    for (i, c) in s.chars().enumerate() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '=' | ':' | '#' | '!' => {
                out.push('\\');
                out.push(c);
            }
            ' ' if is_key || i == 0 => out.push_str("\\ "),
            c if (c as u32) < 0x20 || (c as u32) > 0x7e => {
                let mut buf = [0u16; 2];
                for unit in c.encode_utf16(&mut buf) {
                    out.push_str(&format!("\\u{:04X}", unit));
                }
            }
            c => out.push(c),
        }
    }
    out
}

/// Split a logical line into key and value per the Java properties grammar.
fn split_entry(line: &str) -> (String, String) {
    let trimmed = line.trim_start();
    let mut key_end = trimmed.len();
    let mut escaped = false;
    for (i, c) in trimmed.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if c == '\\' {
            escaped = true;
        } else if c == '=' || c == ':' || c.is_whitespace() {
            key_end = i;
            break;
        }
    }
    let key = &trimmed[..key_end];
    let mut rest = trimmed[key_end..].trim_start_matches([' ', '\t', '\u{c}']);
    if rest.starts_with('=') || rest.starts_with(':') {
        rest = rest[1..].trim_start_matches([' ', '\t', '\u{c}']);
    }
    (unescape(key), unescape(rest))
}

impl Properties {
    pub fn parse(text: &str) -> Self {
        let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let mut lines = Vec::new();
        let mut iter = text.lines().peekable();
        while let Some(line) = iter.next() {
            let t = line.trim_start();
            if t.is_empty() || t.starts_with('#') || t.starts_with('!') {
                lines.push(Line::Raw(line.to_string()));
                continue;
            }
            // Handle continuation lines (odd number of trailing backslashes).
            let mut raw = line.to_string();
            let mut logical = line.to_string();
            while logical.chars().rev().take_while(|c| *c == '\\').count() % 2 == 1 {
                logical.pop();
                match iter.next() {
                    Some(next) => {
                        raw.push_str(newline);
                        raw.push_str(next);
                        logical.push_str(next.trim_start());
                    }
                    None => break,
                }
            }
            let (key, value) = split_entry(&logical);
            lines.push(Line::Entry { key, value, raw: Some(raw) });
        }
        Properties { lines, newline }
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.lines.iter().rev().find_map(|l| match l {
            Line::Entry { key: k, value, .. } if k == key => Some(value.as_str()),
            _ => None,
        })
    }

    pub fn set(&mut self, key: &str, value: &str) {
        for line in self.lines.iter_mut().rev() {
            if let Line::Entry { key: k, value: v, raw } = line {
                if k == key {
                    if v != value {
                        *v = value.to_string();
                        *raw = None;
                    }
                    return;
                }
            }
        }
        self.lines.push(Line::Entry { key: key.to_string(), value: value.to_string(), raw: None });
    }

    pub fn remove(&mut self, key: &str) {
        self.lines.retain(|l| !matches!(l, Line::Entry { key: k, .. } if k == key));
    }

    pub fn entries(&self) -> BTreeMap<String, String> {
        let mut m = BTreeMap::new();
        for l in &self.lines {
            if let Line::Entry { key, value, .. } = l {
                m.insert(key.clone(), value.clone());
            }
        }
        m
    }

    pub fn render(&self) -> String {
        let nl = if self.newline.is_empty() { "\n" } else { self.newline };
        let mut out = String::new();
        for l in &self.lines {
            match l {
                Line::Raw(s) => out.push_str(s),
                Line::Entry { raw: Some(raw), .. } => out.push_str(raw),
                Line::Entry { key, value, raw: None } => {
                    out.push_str(&escape(key, true));
                    out.push('=');
                    out.push_str(&escape(value, false));
                }
            }
            out.push_str(nl);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_untouched_content() {
        let src = "#Minecraft server properties\n#Mon Jan 01\nmotd=\\u00A7aHello World\ncustom.key = keep me\nserver-port=25565\n";
        let mut p = Properties::parse(src);
        assert_eq!(p.get("motd"), Some("§aHello World"));
        assert_eq!(p.get("custom.key"), Some("keep me"));
        assert_eq!(p.render(), src);
        p.set("server-port", "25570");
        p.set("new-key", "a=b: c");
        let out = p.render();
        assert!(out.contains("custom.key = keep me\n"));
        assert!(out.contains("server-port=25570\n"));
        assert!(out.contains("new-key=a\\=b\\: c\n"));
        assert!(out.starts_with("#Minecraft server properties\n"));
        let again = Properties::parse(&out);
        assert_eq!(again.get("new-key"), Some("a=b: c"));
        assert_eq!(again.get("motd"), Some("§aHello World"));
    }

    #[test]
    fn non_ascii_and_continuations() {
        let mut p = Properties::parse("a=1\\\n   2\r\nb:x\r\n");
        assert_eq!(p.get("a"), Some("12"));
        assert_eq!(p.get("b"), Some("x"));
        p.set("motd", "§6Gold ✓");
        let out = p.render();
        assert!(out.contains("motd=\\u00A76Gold \\u2713\r\n"));
        assert_eq!(Properties::parse(&out).get("motd"), Some("§6Gold ✓"));
    }
}
