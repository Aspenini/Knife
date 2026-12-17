//! Minecraft version string helpers.

use std::cmp::Ordering;

/// Numeric release components of a version, e.g. `1.21.4` -> [1, 21, 4],
/// `26.4.1-rc-2` -> [26, 4, 1]. Returns `None` for snapshot ids like `24w14a`.
pub fn release_parts(v: &str) -> Option<Vec<u32>> {
    let head: String = v.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
    if head.is_empty() || v.contains('w') && !v.contains('.') {
        return None;
    }
    let parts: Option<Vec<u32>> = head.split('.').filter(|s| !s.is_empty()).map(|s| s.parse().ok()).collect();
    parts.filter(|p| !p.is_empty())
}

/// Whether a version id denotes a pre-release, release candidate or snapshot.
pub fn is_prerelease(v: &str) -> bool {
    let l = v.to_ascii_lowercase();
    l.contains("-pre") || l.contains("-rc") || l.contains("snapshot") || l.contains("beta")
        || l.contains("alpha") || release_parts(v).is_none()
}

pub fn compare(a: &str, b: &str) -> Ordering {
    match (release_parts(a), release_parts(b)) {
        (Some(x), Some(y)) => {
            let len = x.len().max(y.len());
            for i in 0..len {
                let (p, q) = (x.get(i).copied().unwrap_or(0), y.get(i).copied().unwrap_or(0));
                match p.cmp(&q) {
                    Ordering::Equal => {}
                    o => return o,
                }
            }
            // Same numeric release: a full release sorts after its pre-releases.
            match (is_prerelease(a), is_prerelease(b)) {
                (false, true) => Ordering::Greater,
                (true, false) => Ordering::Less,
                _ => a.cmp(b),
            }
        }
        (Some(_), None) => Ordering::Greater,
        (None, Some(_)) => Ordering::Less,
        (None, None) => a.cmp(b),
    }
}

/// `true` if `v` is at least `min` (numeric release comparison).
pub fn at_least(v: &str, min: &str) -> bool {
    match (release_parts(v), release_parts(min)) {
        (Some(_), Some(_)) => {
            let base: String = v.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
            compare(base.trim_end_matches('.'), min) != Ordering::Less
        }
        // Weekly snapshots are always recent.
        (None, _) => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordering() {
        assert_eq!(compare("1.21.4", "1.21.10"), Ordering::Less);
        assert_eq!(compare("26.1", "1.21.11"), Ordering::Greater);
        assert_eq!(compare("26.4", "26.4-rc-2"), Ordering::Greater);
        assert!(at_least("1.20.5", "1.20.5"));
        assert!(at_least("26.4.1-rc-4", "1.20.5"));
        assert!(!at_least("1.16.5", "1.17"));
        assert!(is_prerelease("1.21.11-pre5"));
        assert!(is_prerelease("24w14a"));
        assert!(!is_prerelease("26.4"));
    }
}
