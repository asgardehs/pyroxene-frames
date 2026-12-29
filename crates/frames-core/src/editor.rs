//! A file open in an editor.
//!
//! A text editor in a webview sees a file differently from the engine. CodeMirror takes every line end as one place,
//! whatever it is in the file, and counts UTF-16 units. The engine counts bytes. So the editor never gives back a whole
//! text, which would have lost the file's line ends. It gives [`Change`]s, and [`Text`] makes them in the text as it is.

use crate::files::{self, Edit, Files, ReadError, Source};
use std::ops::Range;
use std::path::Path;
use std::rc::Rc;

/// One change, in the editor's places. All changes of one step count from the text before the step.
#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    pub span: Range<usize>,
    pub text: String,
}

/// A file's text while it's being edited.
#[derive(Debug)]
pub struct Text {
    /// As it's on disk, as far as is known.
    saved: Rc<Source>,
    text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SaveError {
    /// Someone else wrote the file since it was read, or it's gone.
    ChangedOnDisk,
    Other(String),
}

impl std::fmt::Display for SaveError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            SaveError::ChangedOnDisk => write!(f, "the file was changed by another program since it was opened"),
            SaveError::Other(e) => write!(f, "the file can't be saved: {e}"),
        }
    }
}

/// The next place of the editor in a text: how many bytes it takes, and how many UTF-16 units.
fn step(rest: &str) -> Option<(usize, usize)> {
    if rest.starts_with("\r\n") {
        return Some((2, 1));
    }
    rest.chars().next().map(|c| (c.len_utf8(), c.len_utf16()))
}

impl Text {
    pub fn open(path: &Path) -> Result<Text, ReadError> {
        let saved = Files::new().read(path)?;
        Ok(Text { text: saved.text.clone(), saved })
    }

    /// The text as it goes in the file, but for a byte-order mark.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The text as the editor has it.
    pub fn shown(&self) -> String {
        self.text.replace("\r\n", "\n").replace('\r', "\n")
    }

    pub fn is_changed(&self) -> bool {
        self.text != self.saved.text
    }

    /// How long the editor says the text is.
    pub fn length(&self) -> usize {
        length(&self.text)
    }

    /// The byte at one of the editor's places. None past the end, or in the middle of a character.
    pub fn byte(&self, place: usize) -> Option<usize> {
        self.bytes(&[place]).map(|b| b[0])
    }

    /// The same for more places at once, from first to last.
    fn bytes(&self, places: &[usize]) -> Option<Vec<usize>> {
        let mut out = Vec::with_capacity(places.len());
        let (mut byte, mut at) = (0, 0);
        for &place in places {
            while at < place {
                let (bytes, units) = step(&self.text[byte..])?;
                byte += bytes;
                at += units;
            }
            if at > place {
                return None;
            }
            out.push(byte);
        }
        Some(out)
    }

    /// The editor's place for a byte.
    pub fn place(&self, byte: usize) -> usize {
        let mut byte = byte.min(self.text.len());
        while !self.text.is_char_boundary(byte) {
            byte -= 1;
        }
        // between the two halves of a line end is still before it
        let inside = byte > 0 && self.text[..byte].ends_with('\r') && self.text[byte..].starts_with('\n');
        length(&self.text[..byte - usize::from(inside)])
    }

    /// The line end to use for a new line here: the one of the line before, or else of the line after.
    fn line_end(&self, byte: usize) -> &str {
        let ending = |at: usize| match &self.text[..=at] {
            t if t.ends_with("\r\n") => "\r\n",
            _ if self.text[at..].starts_with("\r\n") => "\r\n",
            _ if self.text[at..].starts_with('\r') => "\r",
            _ => "\n",
        };
        let before = self.text[..byte].rfind(['\r', '\n']);
        before.or_else(|| self.text[byte..].find(['\r', '\n']).map(|n| byte + n)).map_or("\n", ending)
    }

    /// Makes the editor's changes, which come in order and don't overlap. `length` is how long the editor's text is after
    /// them. If the two texts no longer agree, nothing is changed.
    pub fn change(&mut self, changes: &[Change], length: usize) -> bool {
        let places: Vec<usize> = changes.iter().flat_map(|c| [c.span.start, c.span.end]).collect();
        if !places.is_sorted() {
            return false;
        }
        let Some(bytes) = self.bytes(&places) else { return false };
        let edits: Vec<Edit> = changes.iter().zip(bytes.chunks(2)).map(|(c, b)| {
            let text = c.text.replace("\r\n", "\n").replace('\r', "\n");
            let text = if text.contains('\n') { text.replace('\n', self.line_end(b[0])) } else { text };
            Edit { span: b[0]..b[1], text }
        }).collect();
        let text = apply(&self.text, &edits);
        if self::length(&text) != length {
            return false;
        }
        self.text = text;
        true
    }

    /// Writes the file, unless it isn't what it was when it was read.
    pub fn save(&mut self) -> Result<(), SaveError> {
        let path = &self.saved.path;
        let on_disk = std::fs::read(path).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => SaveError::ChangedOnDisk,
            _ => SaveError::Other(e.to_string()),
        })?;
        if on_disk != self.saved.bytes_with(&self.saved.text) {
            return Err(SaveError::ChangedOnDisk);
        }
        if self.is_changed() {
            files::write(path, &self.saved.bytes_with(&self.text)).map_err(|e| SaveError::Other(e.to_string()))?;
            let byte_order_mark = self.saved.byte_order_mark;
            self.saved = Rc::new(Source { path: path.clone(), text: self.text.clone(), byte_order_mark });
        }
        Ok(())
    }
}

fn length(text: &str) -> usize {
    if text.is_ascii() {
        return text.len() - text.matches("\r\n").count();
    }
    text.encode_utf16().count() - text.matches("\r\n").count()
}

/// [`files::apply`], but two line ends that come to stand side by side stay two: `\r` before `\n` would be one,
/// so it becomes `\r\n`.
fn apply(text: &str, edits: &[Edit]) -> String {
    let mut out = files::apply(text, edits);
    // how much longer the text has become before the next edit
    let mut moved = 0isize;
    for e in edits {
        let start = e.span.start.wrapping_add_signed(moved);
        let mut length = e.text.len();
        for end in [false, true] {
            let at = if end { start + length } else { start };
            if out[..at].ends_with('\r') && out[at..].starts_with('\n') {
                out.insert(at, '\n');
                length += 1;
            }
            if e.text.is_empty() {
                break;
            }
        }
        moved += length as isize - e.span.len() as isize;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(text: &str) -> Text {
        Text { saved: Rc::new(Source { path: "a".into(), text: text.into(), byte_order_mark: false }), text: text.into() }
    }

    fn change(from: usize, to: usize, text: &str) -> Change {
        Change { span: from..to, text: text.into() }
    }

    #[test]
    fn places() {
        let t = text("é\r\n😀b\rc\n");
        assert_eq!(t.shown(), "é\n😀b\nc\n");
        let bytes: Vec<_> = (0..=9).map(|p| t.byte(p)).collect();
        assert_eq!(bytes, [Some(0), Some(2), Some(4), None, Some(8), Some(9), Some(10), Some(11), Some(12), None]);
        for place in [0, 1, 2, 4, 5, 6, 7, 8] {
            assert_eq!(t.place(t.byte(place).unwrap()), place);
        }
        assert_eq!((t.length(), t.place(3), t.place(6), t.place(99)), (8, 1, 2, 8));
    }

    #[test]
    fn only_what_is_typed_changes() {
        let mut t = text("a\r\nb\nc\rd");
        // a new line is like the one before it
        assert!(t.change(&[change(3, 3, "x\ny")], 10));
        assert_eq!(t.text(), "a\r\nbx\r\ny\nc\rd");
        assert!(t.change(&[change(0, 1, "é"), change(8, 9, "😀\n")], 12));
        assert_eq!(t.text(), "é\r\nbx\r\ny\nc😀\nd");
        assert!(t.is_changed());
    }

    #[test]
    fn line_ends_that_meet_stay_two() {
        let mut t = text("a\rX\nb");
        assert!(t.change(&[change(2, 3, "")], 4));
        assert_eq!(t.text(), "a\r\n\nb");
        let mut t = text("a\rb\nc");
        assert!(t.change(&[change(3, 3, "\n")], 6));
        assert_eq!(t.shown(), "a\nb\n\nc");
    }

    #[test]
    fn a_text_that_differs_is_refused() {
        let mut t = text("ab");
        assert!(!t.change(&[change(1, 1, "x")], 2));
        assert!(!t.change(&[change(3, 3, "x")], 4));
        assert!(!t.change(&[change(1, 2, ""), change(0, 1, "")], 0));
        assert_eq!(t.text(), "ab");
    }

    /// Any change in any text has to give what the editor has.
    #[test]
    fn random_changes_agree_with_an_editor() {
        let mut seed = 7u64;
        let mut random = move |n: usize| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as usize % n
        };
        let parts = ["a", "é", "😀", "\n", "\r\n", "\r", "<", "日"];
        for _ in 0..3000 {
            let start: String = (0..random(9)).map(|_| parts[random(8)]).collect();
            let mut ours = text(&start);
            // the editor's text, one entry for each of its places
            let mut theirs: Vec<u16> = ours.shown().encode_utf16().collect();
            for _ in 0..4 {
                let (a, b) = (random(theirs.len() + 1), random(theirs.len() + 1));
                let (from, to) = (a.min(b), a.max(b));
                if ours.byte(from).is_none() || ours.byte(to).is_none() {
                    continue;
                }
                let new: String = (0..random(4)).map(|_| parts[random(8)]).collect::<String>().replace("\r\n", "\n").replace('\r', "\n");
                theirs.splice(from..to, new.encode_utf16());
                let before = ours.text().to_string();
                assert!(ours.change(&[change(from, to, &new)], theirs.len()), "{before:?} {from}..{to} {new:?}");
                assert_eq!(ours.shown().encode_utf16().collect::<Vec<_>>(), theirs, "{before:?} {from}..{to} {new:?}");
            }
        }
    }

    #[test]
    fn saving_keeps_the_rest_of_the_file_and_others_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.dita");
        std::fs::write(&path, "\u{FEFF}<a>\r\n</a>\n").unwrap();
        let mut t = Text::open(&path).unwrap();
        assert!(t.change(&[change(3, 3, "b")], 10));
        t.save().unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "\u{FEFF}<a>b\r\n</a>\n");
        assert!(!t.is_changed());

        std::fs::write(&path, "theirs").unwrap();
        assert!(t.change(&[change(0, 0, "x")], 11));
        assert_eq!(t.save(), Err(SaveError::ChangedOnDisk));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "theirs");
        std::fs::remove_file(&path).unwrap();
        assert_eq!(t.save(), Err(SaveError::ChangedOnDisk));
        assert!(!path.exists() && t.is_changed());
    }
}
