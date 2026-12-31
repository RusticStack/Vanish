//! A file that is open for editing: the text on disk, the text on screen, and what still has
//! to be written. Nothing here waits or sends; the binding does, with what [`Document`] says.

use sha2::{Digest, Sha256};

use super::text;

/// How long typing rests before it is written, in milliseconds.
pub const SAVE_AFTER: u64 = 500;

/// Read the file again before a further attempt can make this set any larger.
const MAX_UNCONFIRMED: usize = 32;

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
    /// The revisions it may replace. `None` replaces whatever is there.
    pub replaces: Option<Vec<String>>,
}

/// Why a write could not be confirmed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// The file on disk is not the one that was edited.
    ChangedOnDisk,
    /// The request was refused before the file could be changed.
    Rejected(String),
    /// It may or may not have been written: the connection dropped.
    Unknown(String),
    /// The write may have stopped part way, or the worker may still be writing.
    Failed(String),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Verification {
    #[default]
    Idle,
    Needed,
    Reading {
        retry: bool,
    },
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
    disk_revision: Option<String>,
    /// The text on disk with `\n` line ends, as the editor holds it.
    base: String,
    /// What must be on disk, including an undo while a write may still arrive.
    edited: Option<String>,
    /// The revision of the last attempt while neither the edit nor its line endings changed.
    edited_revision: Option<String>,
    breaks: usize,
    sent: Option<Sent>,
    /// Distinct revisions a write may have left on disk without telling.
    maybe: Vec<String>,
    verification: Verification,
    conflict: bool,
    failure: Option<String>,
    /// Counts the texts that came from outside: the editor starts over with each.
    generation: u32,
}

impl Document {
    /// Restore a local copy before the first read. Even an undo to the old text must
    /// wait for that read: the last write may have arrived after the window closed.
    #[must_use]
    pub fn recover(original: String, text: String) -> Self {
        let mut document = Self::default();
        document.read(Read {
            bytes: original.len() as u64,
            text: original,
            ..Read::default()
        });
        document.verification = Verification::Needed;
        document.replace(text);
        document
    }

    #[must_use]
    pub fn text(&self) -> &str {
        self.edited.as_deref().unwrap_or(&self.base)
    }

    #[must_use]
    pub fn lines(&self) -> usize {
        self.breaks + usize::from(!self.text().ends_with('\n'))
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
        self.sent.is_some() || matches!(self.verification, Verification::Reading { .. })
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
        if !self.editable() {
            return;
        }
        self.breaks = text::edited_breaks(self.text(), &text, self.breaks);
        self.edited_revision = None;
        let dirty = self.saving()
            || self.needs_read()
            || self.conflict
            || !self.maybe.is_empty()
            || text != self.base;
        self.edited = dirty.then_some(text);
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

    /// Takes what is on disk now. Unsaved text stays, and so does the version it was made
    /// from, so that a write of it is refused. True when the text on screen changed.
    pub fn read(&mut self, read: Read) -> bool {
        if self.unsaved() || self.saving() {
            return false;
        }
        self.maybe.clear();
        self.disk_revision = None;
        self.edited_revision = None;
        self.conflict = false;
        self.failure = None;
        let base = plain(&read.text);
        let differs = base != self.base;
        self.disk = read;
        self.base = base;
        if differs {
            self.breaks = self.base.matches('\n').count();
            self.generation += 1;
        }
        differs
    }

    /// What to write now. Nothing while a write is on its way or the user has to choose.
    pub fn save(&mut self) -> Option<Write> {
        if self.sent.is_some() || self.needs_read() || self.conflict || !self.editable() {
            return None;
        }
        let write = self.write()?;
        let disk = self
            .disk_revision
            .get_or_insert_with(|| revision(&self.disk.text));
        let mut replaces = vec![disk.clone()];
        replaces.extend(self.maybe.iter().cloned());
        Some(Write {
            replaces: Some(replaces),
            ..write
        })
    }

    /// Writes the text on screen over whatever is on disk: the user chose it.
    pub fn overwrite(&mut self) -> Option<Write> {
        if self.sent.is_some() || self.needs_read() || !self.editable() {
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
        self.disk_revision = self.edited_revision.take();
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
        let failed = matches!(refusal, Refusal::Failed(_));
        match refusal {
            Refusal::ChangedOnDisk => self.changed_on_disk(),
            Refusal::Rejected(why) => {
                if self.maybe.is_empty()
                    && !self.conflict
                    && self.edited.as_ref() == Some(&self.base)
                {
                    self.edited = None;
                } else {
                    self.failure = Some(why);
                }
            }
            Refusal::Unknown(why) | Refusal::Failed(why) => {
                let written = if self.edited.as_ref() == Some(&sent.text) {
                    self.edited_revision
                        .get_or_insert_with(|| revision(&sent.written))
                        .clone()
                } else {
                    revision(&sent.written)
                };
                if self.disk_revision.as_ref() != Some(&written) && !self.maybe.contains(&written) {
                    self.maybe.push(written);
                }
                if failed || self.conflict || self.maybe.len() >= MAX_UNCONFIRMED {
                    self.verification = Verification::Needed;
                }
                self.failure = Some(why);
            }
        }
    }

    /// A possibly partial write or too many lost replies require a fresh read before saving.
    #[must_use]
    pub fn needs_read(&self) -> bool {
        self.verification != Verification::Idle
    }

    /// A retry requested during a read waits for that same answer.
    pub fn verify(&mut self, retry: bool) -> bool {
        match &mut self.verification {
            Verification::Idle => false,
            Verification::Needed => {
                self.verification = Verification::Reading { retry };
                true
            }
            Verification::Reading { retry: again } => {
                *again |= retry;
                false
            }
        }
    }

    /// A failed read proves nothing. Keep the error, text and every revision.
    pub fn unavailable(&mut self) {
        if matches!(self.verification, Verification::Reading { .. }) {
            self.verification = Verification::Needed;
            self.failure.get_or_insert_with(|| {
                "Could not check the file on disk. Your edits are still on this device.".into()
            });
        }
    }

    /// The worker finished and this is what is on disk. A missing file, or text unlike
    /// anything we could have written, is a conflict. True to resume a waiting save.
    pub fn verified(&mut self, read: Option<Read>) -> bool {
        let Verification::Reading { retry } = self.verification else {
            return false;
        };
        self.verification = Verification::Idle;
        let Some(read) = read.filter(|read| !read.truncated && !read.read_only) else {
            self.changed_on_disk();
            return false;
        };
        if read.text != self.disk.text {
            let base = plain(&read.text);
            let current = revision(&read.text);
            if self.edited.as_ref() != Some(&base) && !self.maybe.contains(&current) {
                self.changed_on_disk();
                return false;
            }
            self.base = base;
            self.disk_revision = Some(current);
            self.edited_revision = None;
        }
        self.disk = read;
        self.maybe.clear();
        self.conflict = false;
        if self.edited.as_ref() == Some(&self.base) {
            self.edited = None;
            self.edited_revision = None;
            self.failure = None;
        }
        retry && self.unsaved()
    }

    fn changed_on_disk(&mut self) {
        self.maybe.clear();
        self.edited_revision = None;
        self.conflict = self.unsaved();
        self.failure = None;
    }

    /// Drops the text on screen for the one on disk.
    pub fn discard(&mut self) {
        if self.saving() {
            return;
        }
        self.maybe.clear();
        self.verification = Verification::Idle;
        self.edited_revision = None;
        if self.edited.take().is_some() {
            self.breaks = self.base.matches('\n').count();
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

    fn read(text: &str) -> Read {
        Read {
            text: text.to_owned(),
            bytes: text.len() as u64,
            ..Read::default()
        }
    }

    fn open(text: &str) -> Document {
        let mut file = Document::default();
        file.read(read(text));
        file
    }

    #[test]
    fn a_recovered_edit_checks_the_original_before_writing() {
        let mut file = Document::recover("a\r\nb".into(), "a\nc".into());
        assert_eq!(file.text(), "a\nc");
        assert_eq!(file.lines(), 2);
        assert!(file.unsaved());
        assert!(file.save().is_none());
        assert!(file.verify(true));
        assert!(file.failure().is_none());
        file.unavailable();
        assert_eq!(file.text(), "a\nc");
        assert!(file.failure().is_some());
        assert!(file.verify(true));
        assert!(file.verified(Some(read("a\r\nb"))));
        let write = file.save().unwrap();
        assert_eq!(write.text, "a\r\nc");
        assert_eq!(write.replaces, Some(vec![revision("a\r\nb")]));
        assert!(!file.saved());
        assert!(!file.unsaved());
    }

    #[test]
    fn recovery_keeps_other_writers_and_recognizes_a_lost_reply() {
        let mut file = Document::recover("before".into(), String::new());
        assert!(file.verify(true));
        assert!(!file.verified(Some(read("somebody else"))));
        assert!(file.conflict());
        assert!(file.save().is_none());
        assert_eq!(file.text(), "");
        assert!(file.unsaved());

        let mut file = Document::recover("before".into(), "sent".into());
        assert!(file.verify(true));
        assert!(!file.verified(Some(read("sent"))));
        assert!(!file.unsaved());
        assert!(file.failure().is_none());

        let mut file = Document::recover("before".into(), "before".into());
        assert!(file.unsaved());
        assert!(file.verify(true));
        assert!(!file.verified(Some(read("sent"))));
        assert!(file.conflict());
        assert_eq!(file.text(), "before");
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
    fn undo_while_a_write_is_under_way_survives_its_acknowledgement() {
        let mut file = open("one\r\n");
        file.edit("one\ntwo\n".to_owned());
        file.save().unwrap();
        file.edit("one\n".to_owned());
        assert!(file.unsaved());
        assert!(file.saved());
        assert_eq!(file.text(), "one\n");
        let undo = file.save().unwrap();
        assert_eq!(undo.text, "one\r\n");
        assert_eq!(undo.replaces, Some(vec![revision("one\r\ntwo\r\n")]));
        assert!(!file.saved());
        assert_eq!(file.disk().text, "one\r\n");
    }

    #[test]
    fn undo_after_disconnect_can_reverse_only_our_own_write() {
        let mut file = open("one");
        file.edit("two".to_owned());
        file.save().unwrap();
        file.refused(Refusal::Unknown("offline".to_owned()));
        file.edit("one".to_owned());
        assert!(file.unsaved());
        assert!(!file.read(Read {
            text: "two".to_owned(),
            ..Read::default()
        }));
        let undo = file.save().unwrap();
        assert_eq!(undo.text, "one");
        assert_eq!(undo.replaces, Some(vec![revision("one"), revision("two")]));
        file.refused(Refusal::ChangedOnDisk);
        assert!(file.conflict());
        assert!(file.save().is_none());
        assert_eq!(file.text(), "one");
    }

    #[test]
    fn only_a_proven_refusal_leaves_its_undo_clean() {
        let mut file = open("one");
        file.edit("two".to_owned());
        file.save().unwrap();
        file.edit("one".to_owned());
        file.refused(Refusal::Rejected("offline before sending".to_owned()));
        assert!(!file.unsaved());
        assert_eq!(file.failure(), None);
        assert!(file.save().is_none());
    }

    #[test]
    fn a_refusal_before_sending_does_not_rule_out_an_earlier_lost_reply() {
        let mut file = open("one");
        file.edit("two".to_owned());
        file.save().unwrap();
        file.refused(Refusal::Unknown("offline".to_owned()));
        file.edit("one".to_owned());
        file.save().unwrap();
        file.refused(Refusal::Rejected("busy".to_owned()));
        assert!(file.unsaved());
        assert_eq!(file.failure(), Some("busy"));
        assert_eq!(
            file.save().unwrap().replaces,
            Some(vec![revision("one"), revision("two")])
        );
    }

    fn uncertain_undo() -> Document {
        let mut file = open("one\r\n");
        file.edit("two\n".to_owned());
        assert_eq!(file.save().unwrap().text, "two\r\n");
        file.edit("one\n".to_owned());
        file.refused(Refusal::Failed("disk full".to_owned()));
        assert_eq!(file.failure(), Some("disk full"));
        assert!(file.unsaved() && file.needs_read());
        assert!(file.save().is_none() && file.overwrite().is_none());
        assert!(file.verify(false));
        file
    }

    #[test]
    fn a_partial_write_or_an_external_edit_cannot_erase_the_undo() {
        for disk in [
            Some(read("tw")),
            Some(read("two\n")),
            Some(read("someone else\r\n")),
            Some(Read {
                truncated: true,
                ..read("one\r\n")
            }),
            Some(Read {
                read_only: true,
                ..read("one\r\n")
            }),
            None,
        ] {
            let mut file = uncertain_undo();
            assert!(!file.verify(true));
            assert!(!file.verified(disk));
            assert!(file.unsaved() && file.conflict());
            assert_eq!(file.text(), "one\n");
            file.edit("one\n".to_owned());
            assert!(file.unsaved() && file.save().is_none());
            assert_eq!(file.overwrite().unwrap().text, "one\r\n");
        }
    }

    #[test]
    fn a_write_that_failed_before_changing_the_file_is_clean_only_after_a_read() {
        let mut file = uncertain_undo();
        file.unavailable();
        assert!(file.unsaved() && !file.saving() && file.needs_read());
        assert_eq!(file.failure(), Some("disk full"));
        assert!(file.verify(true));
        assert!(!file.verified(Some(read("one\r\n"))));
        assert_eq!(file.disk().text, "one\r\n");
        assert!(!file.unsaved() && !file.conflict() && !file.needs_read());
        assert_eq!(file.failure(), None);
    }

    #[test]
    fn a_late_success_leaves_the_undo_ready_to_replace_just_that_revision() {
        let mut file = uncertain_undo();
        assert!(!file.verified(Some(read("two\r\n"))));
        assert_eq!(file.disk().text, "two\r\n");
        assert!(file.unsaved() && !file.conflict());
        assert_eq!(file.failure(), Some("disk full"));
        let undo = file.save().unwrap();
        assert_eq!(undo.text, "one\r\n");
        assert_eq!(undo.replaces, Some(vec![revision("two\r\n")]));
        file.refused(Refusal::ChangedOnDisk);
        assert!(file.conflict() && file.unsaved());
        assert_eq!(file.text(), "one\n");
    }

    #[test]
    fn typing_during_verification_resumes_only_after_that_read() {
        let mut file = uncertain_undo();
        file.edit("three\n".to_owned());
        assert!(!file.verify(true));
        assert!(file.verified(Some(read("two\r\n"))));
        assert_eq!(file.save().unwrap().text, "three\r\n");
        assert!(!file.saved());
        assert_eq!(file.disk().text, "three\r\n");
    }

    #[test]
    fn a_hundred_lost_replies_keep_one_distinct_written_revision() {
        let mut file = open("a\r\n");
        file.edit("b😀\n".to_owned());
        for _ in 0..100 {
            let write = file.save().unwrap();
            assert_eq!(write.text, "b😀\r\n");
            file.refused(Refusal::Unknown("offline".to_owned()));
        }
        assert_eq!(file.maybe, [revision("b😀\r\n")]);
        assert!(!file.needs_read());
        file.edit("c\n".to_owned());
        let next = file.save().unwrap();
        assert_eq!(
            next.replaces,
            Some(vec![revision("a\r\n"), revision("b😀\r\n")])
        );
        file.refused(Refusal::Unknown("offline".to_owned()));
        assert_eq!(file.maybe, [revision("b😀\r\n"), revision("c\r\n")]);
        assert_eq!(file.text(), "c\n");
    }

    #[test]
    fn a_full_set_of_revisions_needs_a_read_without_forgetting_even_the_oldest() {
        let mut file = open("base");
        for n in 0..MAX_UNCONFIRMED {
            file.edit(n.to_string());
            file.save().unwrap();
            file.refused(Refusal::Unknown("offline".to_owned()));
        }
        file.edit("keep me".to_owned());
        assert!(file.needs_read() && file.save().is_none());
        assert!(file.verify(true));
        file.unavailable();
        assert_eq!(file.maybe.len(), MAX_UNCONFIRMED);
        assert!(file.unsaved() && file.verify(true));
        let mut other = file.clone();
        assert!(!other.verified(Some(read("unexpected"))));
        assert!(other.conflict() && other.save().is_none());
        assert_eq!(other.text(), "keep me");
        assert!(file.verified(Some(read("0"))));
        assert!(file.maybe.is_empty());
        let next = file.save().unwrap();
        assert_eq!(next.text, "keep me");
        assert_eq!(next.replaces, Some(vec![revision("0")]));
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
    fn line_count_follows_paste_composition_undo_and_discard() {
        let start = "界\n".repeat(900);
        let end = "π\n".repeat(1000);
        let original = format!("{start}{end}");
        let mut file = open(&original);
        for middle in ["k", "か", "漢字😀", "😀\n漢\n\n字", "", "\n"] {
            let next = format!("{start}{middle}{end}");
            file.edit(next.clone());
            assert_eq!(file.text(), next);
            assert_eq!(file.lines(), text::count(&next));
            assert_eq!(file.unsaved(), !middle.is_empty());
        }
        for next in ["", "a", "a\n", "\n\n", "a\n\nb", &original] {
            file.edit(next.to_owned());
            assert_eq!(file.lines(), text::count(next));
        }
        file.replace("outside\n".to_owned());
        assert_eq!(file.lines(), 1);
        file.discard();
        assert_eq!(file.lines(), text::count(&original));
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
            let mut file = Document::default();
            file.read(Read {
                text: "a".to_owned(),
                bytes: 1,
                truncated,
                read_only,
            });
            assert!(!file.editable());
            file.edit("b".to_owned());
            assert_eq!(file.save(), None);
            assert_eq!(file.overwrite(), None);
            assert_eq!(file.text(), "a");
            assert!(!file.unsaved());
        }
    }
}
