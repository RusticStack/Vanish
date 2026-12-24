//! A file that is open for editing: the text on disk, the text on screen, and what still has
//! to be written. Nothing here waits or sends; the binding does, with what [`Document`] says.

use sha2::{Digest, Sha256};

/// How long typing rests before it is written, in milliseconds.
pub const SAVE_AFTER: u64 = 500;

/// The server's name for a text: its length in UTF-16 units and its SHA-256.
#[must_use]
pub fn revision(text: &str) -> String {
    use std::fmt::Write as _;
    let mut name = format!("{}:", text.encode_utf16().count());
    for byte in Sha256::digest(text.as_bytes()) {
        // Writing to a string cannot fail.
        let _ = write!(name, "{byte:02x}");
    }
    name
}

/// What the server read.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Read {
    pub text: String,
    /// The size of the whole file; `text` may be only its start.
    pub bytes: u64,
    pub truncated: bool,
    /// The server does not let this file be written.
    pub read_only: bool,
}

/// A write to send.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Write {
    pub text: String,
    /// The texts it may replace. `None` replaces whatever is there.
    pub replaces: Option<Vec<String>>,
}

/// Why a write did not happen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// The file on disk is not the one that was edited.
    ChangedOnDisk,
    /// It may or may not have been written: the connection dropped.
    Unknown(String),
    Failed(String),
}

#[derive(Debug, Clone)]
struct Sent {
    /// As in the editor.
    text: String,
    /// As written.
    written: String,
}

/// One open file.
#[derive(Debug, Clone, Default)]
pub struct Document {
    disk: Read,
    /// The text on disk with `\n` line ends, as the editor holds it.
    base: String,
    /// The text on screen when it differs from `base`.
    edited: Option<String>,
    sent: Option<Sent>,
    /// Texts a write may have left on disk without telling.
    maybe: Vec<String>,
    conflict: bool,
    failure: Option<String>,
    /// Counts the texts that came from outside: the editor starts over with each.
    generation: u32,
}

impl Document {
    #[must_use]
    pub fn new(read: Read) -> Self {
        Self {
            base: plain(&read.text),
            disk: read,
            generation: 1,
            ..Self::default()
        }
    }

    /// The text to show.
    #[must_use]
    pub fn text(&self) -> &str {
        self.edited.as_deref().unwrap_or(&self.base)
    }

    #[must_use]
    pub fn generation(&self) -> u32 {
        self.generation
    }

    #[must_use]
    pub fn disk(&self) -> &Read {
        &self.disk
    }

    /// The whole file is here and the server lets it be written.
    #[must_use]
    pub fn editable(&self) -> bool {
        !self.disk.truncated && !self.disk.read_only
    }

    /// The screen shows something that is not on disk yet.
    #[must_use]
    pub fn unsaved(&self) -> bool {
        self.edited.is_some()
    }

    #[must_use]
    pub fn saving(&self) -> bool {
        self.sent.is_some()
    }

    /// The file on disk was changed by someone else: the user has to choose.
    #[must_use]
    pub fn conflict(&self) -> bool {
        self.conflict
    }

    /// Why the last write failed.
    #[must_use]
    pub fn failure(&self) -> Option<&str> {
        self.failure.as_deref()
    }

    /// Takes the text of the editor.
    pub fn edit(&mut self, text: String) {
        self.edited = (text != self.base).then_some(text);
        if self.edited.is_none() {
            self.conflict = false;
            self.failure = None;
        }
    }

    /// Takes a text that was changed outside the editor, which starts over with it.
    pub fn replace(&mut self, text: String) {
        self.edit(text);
        self.generation += 1;
    }

    /// Whether the text on disk begins like this.
    #[must_use]
    pub fn starts_with(&self, start: &str) -> bool {
        self.disk.text.starts_with(start)
    }

    /// Takes what is on disk now. Unsaved text stays, and so does the version it was made
    /// from, so that a write of it is refused. True when the text on screen changed.
    pub fn read(&mut self, read: Read) -> bool {
        if self.unsaved() || self.saving() {
            return false;
        }
        self.maybe.clear();
        self.conflict = false;
        self.failure = None;
        let base = plain(&read.text);
        let differs = base != self.base;
        self.disk = read;
        self.base = base;
        if differs {
            self.generation += 1;
        }
        differs
    }

    /// What to write now. Nothing while a write is on its way or the user has to choose.
    pub fn save(&mut self) -> Option<Write> {
        if self.sent.is_some() || self.conflict || !self.editable() {
            return None;
        }
        let write = self.write()?;
        let mut replaces = vec![revision(&self.disk.text)];
        replaces.extend(self.maybe.iter().map(|text| revision(text)));
        Some(Write {
            replaces: Some(replaces),
            ..write
        })
    }

    /// Writes the text on screen over whatever is on disk: the user chose it.
    pub fn overwrite(&mut self) -> Option<Write> {
        if self.sent.is_some() {
            return None;
        }
        self.write()
    }

    fn write(&mut self) -> Option<Write> {
        let text = self.edited.clone()?;
        let written = with_line_ends(&text, &self.disk.text);
        self.sent = Some(Sent {
            text,
            written: written.clone(),
        });
        self.failure = None;
        Some(Write {
            text: written,
            replaces: None,
        })
    }

    /// The write arrived. True when there is more to write.
    pub fn saved(&mut self) -> bool {
        let Some(sent) = self.sent.take() else {
            return false;
        };
        self.disk.bytes = sent.written.len() as u64;
        self.disk.text = sent.written;
        self.base = sent.text;
        self.maybe.clear();
        self.conflict = false;
        self.failure = None;
        if self.edited.as_ref() == Some(&self.base) {
            self.edited = None;
        }
        self.unsaved()
    }

    pub fn refused(&mut self, refusal: Refusal) {
        let Some(sent) = self.sent.take() else {
            return;
        };
        match refusal {
            Refusal::ChangedOnDisk => self.conflict = self.unsaved(),
            Refusal::Unknown(why) => {
                self.maybe.push(sent.written);
                self.failure = Some(why);
            }
            Refusal::Failed(why) => self.failure = Some(why),
        }
    }

    /// Drops the text on screen for the one on disk.
    pub fn discard(&mut self) {
        if self.edited.take().is_some() {
            self.generation += 1;
        }
        self.conflict = false;
        self.failure = None;
    }
}

fn plain(text: &str) -> String {
    text.replace("\r\n", "\n")
}

/// `text` with the line ends of the `original`: lines before and after the changed part keep
/// theirs, new ones take the kind the file mostly has.
fn with_line_ends(text: &str, original: &str) -> String {
    let crlf = original.matches("\r\n").count();
    if crlf == 0 {
        return text.to_owned();
    }
    let usual = if crlf * 2 >= original.matches('\n').count() {
        "\r\n"
    } else {
        "\n"
    };
    let before: Vec<&str> = original.split_inclusive('\n').collect();
    let after: Vec<&str> = text.split_inclusive('\n').collect();
    let same = |a: &str, b: &str| line(a) == line(b) && a.ends_with('\n') == b.ends_with('\n');
    let head = before
        .iter()
        .zip(&after)
        .take_while(|(a, b)| same(a, b))
        .count();
    let tail = before[head..]
        .iter()
        .rev()
        .zip(after[head..].iter().rev())
        .take_while(|(a, b)| same(a, b))
        .count();
    let mut result = String::with_capacity(text.len() + after.len());
    result.extend(before[..head].iter().copied());
    for changed in &after[head..after.len() - tail] {
        result.push_str(line(changed));
        if changed.ends_with('\n') {
            result.push_str(usual);
        }
    }
    result.extend(before[before.len() - tail..].iter().copied());
    result
}

fn line(text: &str) -> &str {
    let text = text.strip_suffix('\n').unwrap_or(text);
    text.strip_suffix('\r').unwrap_or(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open(text: &str) -> Document {
        Document::new(Read {
            text: text.to_owned(),
            bytes: text.len() as u64,
            ..Read::default()
        })
    }

    #[test]
    fn the_revision_is_the_servers() {
        // vanish-workspace, `content_revision`: an emoji counts twice.
        assert!(revision("a😀").starts_with("3:"));
        assert_eq!(
            revision(""),
            "0:e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }

    #[test]
    fn typing_while_a_write_is_under_way_is_written_next() {
        let mut file = open("one\n");
        assert_eq!(file.save(), None);
        file.edit("two\n".to_owned());
        let write = file.save().unwrap();
        assert_eq!(write.text, "two\n");
        assert_eq!(write.replaces, Some(vec![revision("one\n")]));
        assert!(file.saving() && file.save().is_none());
        file.edit("three\n".to_owned());
        assert!(file.saved());
        assert_eq!(file.save().unwrap().replaces, Some(vec![revision("two\n")]));
        assert!(!file.saved());
        assert!(!file.unsaved() && file.text() == "three\n");
        assert_eq!(file.generation(), 1);
    }

    #[test]
    fn a_change_on_disk_is_not_overwritten_until_the_user_says_so() {
        let mut file = open("one\n");
        file.edit("mine\n".to_owned());
        file.save();
        file.refused(Refusal::ChangedOnDisk);
        assert!(file.conflict() && file.unsaved());
        assert_eq!(file.save(), None);
        assert!(!file.read(Read {
            text: "theirs\n".to_owned(),
            ..Read::default()
        }));
        assert_eq!(file.overwrite().unwrap().replaces, None);
        file.saved();
        assert!(!file.conflict() && !file.unsaved());
    }

    #[test]
    fn dropping_my_changes_shows_the_file_on_disk() {
        let mut file = open("one\n");
        file.edit("mine\n".to_owned());
        file.save();
        file.refused(Refusal::ChangedOnDisk);
        file.discard();
        assert_eq!((file.text(), file.generation()), ("one\n", 2));
        assert!(file.read(Read {
            text: "theirs\n".to_owned(),
            ..Read::default()
        }));
        assert_eq!((file.text(), file.generation()), ("theirs\n", 3));
    }

    #[test]
    fn a_write_with_an_unknown_end_may_have_arrived() {
        let mut file = open("one\n");
        file.edit("two\n".to_owned());
        file.save();
        file.refused(Refusal::Unknown("gone".to_owned()));
        assert_eq!(file.failure(), Some("gone"));
        let again = file.save().unwrap();
        assert_eq!(
            again.replaces,
            Some(vec![revision("one\n"), revision("two\n")])
        );
    }

    #[test]
    fn going_back_to_the_text_on_disk_is_no_change() {
        let mut file = open("a\r\nb\r\n");
        assert_eq!(file.text(), "a\nb\n");
        file.edit("a\nbc\n".to_owned());
        assert!(file.unsaved());
        file.edit("a\nb\n".to_owned());
        assert!(!file.unsaved() && file.save().is_none());
    }

    #[test]
    fn lines_that_did_not_change_keep_their_ends() {
        let mixed = "a\r\nb\nc\r\nd\r\ne";
        assert_eq!(
            with_line_ends("a\nb\nX\nY\nd\ne", mixed),
            "a\r\nb\nX\r\nY\r\nd\r\ne"
        );
        assert_eq!(with_line_ends("a\nb\nc\nd\ne", mixed), mixed);
        assert_eq!(
            with_line_ends("a\nb\nc\nd\ne\n", mixed),
            "a\r\nb\nc\r\nd\r\ne\r\n"
        );
        assert_eq!(with_line_ends("", mixed), "");
        assert_eq!(with_line_ends("x\n", "a\nb\n"), "x\n");
    }

    #[test]
    fn a_cut_or_protected_file_is_not_written() {
        for (truncated, read_only) in [(true, false), (false, true)] {
            let mut file = Document::new(Read {
                text: "a".to_owned(),
                bytes: 1,
                truncated,
                read_only,
            });
            assert!(!file.editable());
            file.edit("b".to_owned());
            assert_eq!(file.save(), None);
        }
    }
}
