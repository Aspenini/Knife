//! Minimal comment-preserving editing of block-style YAML documents
//! (paper-global.yml, spigot.yml, ...). Only scalar values at a key path are
//! changed; every other line is left untouched.

#[derive(Debug, Clone, PartialEq)]
pub enum Scalar {
    Bool(bool),
    Int(i64),
    Str(String),
}

impl Scalar {
    fn render(&self) -> String {
        match self {
            Scalar::Bool(b) => b.to_string(),
            Scalar::Int(i) => i.to_string(),
            Scalar::Str(s) => format!("'{}'", s.replace('\'', "''")),
        }
    }
}

fn indent_of(line: &str) -> usize {
    line.len() - line.trim_start_matches(' ').len()
}

fn is_content(line: &str) -> bool {
    let t = line.trim();
    !t.is_empty() && !t.starts_with('#')
}

/// If `line` is `key:` or `key: value`, return the key (quotes stripped).
fn key_of(line: &str) -> Option<String> {
    let t = line.trim_start();
    if t.starts_with('-') || t.starts_with('#') {
        return None;
    }
    let (key, rest) = if let Some(stripped) = t.strip_prefix('\'').or_else(|| t.strip_prefix('"')) {
        let q = t.chars().next().unwrap();
        let end = stripped.find(q)?;
        (stripped[..end].to_string(), &stripped[end + 1..])
    } else {
        let end = t.find(':')?;
        (t[..end].trim_end().to_string(), &t[end..])
    };
    let rest = rest.trim_start();
    if rest.starts_with(':') && (rest.len() == 1 || rest[1..].starts_with([' ', '\t'])) {
        Some(key)
    } else {
        None
    }
}

/// Lines `[start, end)` that form the block of children under the mapping at `line_idx`.
fn child_range(lines: &[String], line_idx: Option<usize>) -> (usize, usize, Option<usize>) {
    let (start, parent_indent) = match line_idx {
        Some(i) => (i + 1, Some(indent_of(&lines[i]))),
        None => (0, None),
    };
    let mut end = start;
    let mut child_indent = None;
    for (i, line) in lines.iter().enumerate().skip(start) {
        if !is_content(line) {
            continue;
        }
        let ind = indent_of(line);
        if let Some(p) = parent_indent {
            if ind <= p {
                break;
            }
        }
        if child_indent.is_none() {
            child_indent = Some(ind);
        }
        end = i + 1;
    }
    if end < start {
        end = start;
    }
    (start, end, child_indent)
}

fn find_child(lines: &[String], parent: Option<usize>, key: &str) -> Option<usize> {
    let (start, end, child_indent) = child_range(lines, parent);
    let ci = child_indent?;
    (start..end).find(|&i| is_content(&lines[i]) && indent_of(&lines[i]) == ci && key_of(&lines[i]).as_deref() == Some(key))
}

fn render_key(key: &str) -> String {
    if key.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.') {
        key.to_string()
    } else {
        format!("'{}'", key.replace('\'', "''"))
    }
}

/// Read the raw scalar at a path (without quotes), if present.
pub fn get(doc: &str, path: &[&str]) -> Option<String> {
    let lines: Vec<String> = doc.lines().map(str::to_string).collect();
    let mut cur = None;
    for key in path {
        cur = Some(find_child(&lines, cur, key)?);
    }
    let line = &lines[cur?];
    let after = line[line.find(':')? + 1..].trim();
    let after = after.split(" #").next().unwrap_or(after).trim();
    Some(after.trim_matches('\'').trim_matches('"').to_string())
}

/// Set a scalar at `path`, creating intermediate mappings as needed.
pub fn set(doc: &str, path: &[&str], value: Scalar) -> String {
    let newline = if doc.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<String> = doc.lines().map(str::to_string).collect();
    let mut cur: Option<usize> = None;
    for (depth, key) in path.iter().enumerate() {
        let last = depth == path.len() - 1;
        match find_child(&lines, cur, key) {
            Some(i) => {
                if last {
                    let ind = indent_of(&lines[i]);
                    lines[i] = format!("{}{}: {}", " ".repeat(ind), render_key(key), value.render());
                }
                cur = Some(i);
            }
            None => {
                let (_, end, child_indent) = child_range(&lines, cur);
                let ind = child_indent.unwrap_or_else(|| cur.map(|c| indent_of(&lines[c]) + 2).unwrap_or(0));
                let insert_at = match cur {
                    Some(c) => end.max(c + 1),
                    None => lines.len(),
                };
                let line = if last {
                    format!("{}{}: {}", " ".repeat(ind), render_key(key), value.render())
                } else {
                    format!("{}{}:", " ".repeat(ind), render_key(key))
                };
                lines.insert(insert_at, line);
                cur = Some(insert_at);
            }
        }
    }
    let mut out = lines.join(newline);
    out.push_str(newline);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAPER: &str = "# This is the global configuration file for Paper.\n_version: 29\nproxies:\n  bungee-cord:\n    online-mode: true\n  velocity:\n    enabled: false\n    online-mode: false\n    secret: ''\nscoreboards:\n  save-empty-scoreboard-teams: true\n";

    #[test]
    fn edits_in_place() {
        let out = set(PAPER, &["proxies", "velocity", "enabled"], Scalar::Bool(true));
        let out = set(&out, &["proxies", "velocity", "secret"], Scalar::Str("abc'd".into()));
        assert!(out.starts_with("# This is the global configuration file for Paper.\n"));
        assert!(out.contains("  velocity:\n    enabled: true\n    online-mode: false\n    secret: 'abc''d'\n"));
        assert!(out.contains("scoreboards:\n  save-empty-scoreboard-teams: true"));
        assert_eq!(get(&out, &["proxies", "velocity", "enabled"]).as_deref(), Some("true"));
        let parsed: serde_yaml::Value = serde_yaml::from_str(&out).unwrap();
        assert_eq!(parsed["proxies"]["velocity"]["secret"].as_str(), Some("abc'd"));
    }

    #[test]
    fn creates_missing_paths() {
        let out = set("", &["settings", "bungeecord"], Scalar::Bool(true));
        assert_eq!(out, "settings:\n  bungeecord: true\n");
        let out = set(PAPER, &["proxies", "velocity", "new-key"], Scalar::Int(5));
        let parsed: serde_yaml::Value = serde_yaml::from_str(&out).unwrap();
        assert_eq!(parsed["proxies"]["velocity"]["new-key"].as_i64(), Some(5));
        assert_eq!(parsed["scoreboards"]["save-empty-scoreboard-teams"].as_bool(), Some(true));
        let out = set(PAPER, &["unsupported", "deep", "x"], Scalar::Bool(false));
        let parsed: serde_yaml::Value = serde_yaml::from_str(&out).unwrap();
        assert_eq!(parsed["unsupported"]["deep"]["x"].as_bool(), Some(false));
    }
}
