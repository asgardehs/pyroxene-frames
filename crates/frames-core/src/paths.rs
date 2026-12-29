//! Paths as documents write them: with `/`, relative to the file they are in.

use std::path::{Component, Path, PathBuf};

/// Works out `.` and `..` without looking at the disk, so a path that doesn't exist can be named too.
pub fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => match out.components().next_back() {
                Some(Component::Normal(_)) => {
                    out.pop();
                }
                Some(Component::RootDir | Component::Prefix(_)) => {}
                _ => out.push(".."),
            },
            other => out.push(other),
        }
    }
    out
}

/// `path` as written from the folder `from`, with `/` between the parts. Both must be absolute, or both relative
/// to the same folder. None when there's no way between them (two Windows drives).
pub fn relative(from: &Path, path: &Path) -> Option<String> {
    let (from, path) = (normalize(from), normalize(path));
    let (a, b): (Vec<_>, Vec<_>) = (from.components().collect(), path.components().collect());
    let same = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    if same == 0 && (from.is_absolute() || path.is_absolute()) {
        return None;
    }
    let mut parts: Vec<String> = vec!["..".into(); a.len() - same];
    parts.extend(b[same..].iter().map(|c| c.as_os_str().to_string_lossy().into_owned()));
    Some(if parts.is_empty() { ".".into() } else { parts.join("/") })
}

/// The folder a file is in.
pub fn folder(file: &Path) -> &Path {
    file.parent().unwrap_or(Path::new(""))
}

/// The file's extension in lower case, or "".
pub fn extension(path: &Path) -> String {
    path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

/// `http:`, `mailto:` and so on. One letter is a Windows drive, not a scheme.
pub fn has_scheme(address: &str) -> bool {
    address.split_once(':').is_some_and(|(scheme, _)| {
        scheme.len() > 1
            && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
    })
}

/// Undoes `%20` and the like. A `%` that isn't followed by two hex digits stays, and so does an escape that
/// wouldn't be UTF-8.
pub fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = (bytes[i] == b'%')
            .then(|| text.get(i + 1..i + 3))
            .flatten()
            .filter(|h| h.bytes().all(|b| b.is_ascii_hexdigit()))
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match hex {
            Some(byte) => {
                out.push(byte);
                i += 3;
            }
            None => {
                out.push(bytes[i]);
                i += 1;
            }
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| text.to_string())
}

/// Escapes what can't stand in the path of an address. Letters outside ASCII stay readable, which every format
/// here allows (they are IRIs).
pub fn percent_encode(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for c in path.chars() {
        if c.is_ascii_control() || " \"#%<>?[\\]^`{|}".contains(c) {
            out.push_str(&format!("%{:02X}", c as u32));
        } else {
            out.push(c);
        }
    }
    out
}

/// An address in its parts: the path, `?query` and `#fragment` (each with its mark, or empty).
pub fn split_address(address: &str) -> (&str, &str, &str) {
    let (rest, fragment) = address.split_at(address.find('#').unwrap_or(address.len()));
    let (path, query) = rest.split_at(rest.find('?').unwrap_or(rest.len()));
    (path, query, fragment)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_without_the_disk() {
        let n = |p: &str| normalize(Path::new(p)).to_string_lossy().replace('\\', "/");
        assert_eq!(n("a/./b/../c.md"), "a/c.md");
        assert_eq!(n("../a"), "../a");
        assert_eq!(n("a/../../b"), "../b");
        assert_eq!(n("/a/../../b"), "/b");
    }

    #[test]
    fn writes_relative_paths() {
        let r = |from: &str, to: &str| relative(Path::new(from), Path::new(to)).unwrap();
        assert_eq!(r("/p/docs", "/p/docs/a.md"), "a.md");
        assert_eq!(r("/p/docs/x", "/p/docs/a.md"), "../a.md");
        assert_eq!(r("/p/docs/x", "/p/img/a b.png"), "../../img/a b.png");
        assert_eq!(r("", "a/b.md"), "a/b.md");
        assert_eq!(r("a", "a"), ".");
    }

    #[test]
    fn percent_escapes_round_trip() {
        for path in ["a b.md", "100%.md", "a#b?.md", "é/ü.md", "a%20b.md"] {
            assert_eq!(percent_decode(&percent_encode(path)), path);
        }
        assert_eq!(percent_decode("100%"), "100%");
        assert_eq!(percent_decode("%é1"), "%é1");
        assert_eq!(percent_decode("%+1a"), "%+1a");
    }

    #[test]
    fn schemes() {
        assert!(has_scheme("https://a"));
        assert!(has_scheme("mailto:a@b"));
        assert!(!has_scheme("C:/a.md"));
        assert!(!has_scheme("a/b:c.md"));
        assert!(!has_scheme("a.md"));
    }
}
