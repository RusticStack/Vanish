//! What a message carries of a note on a page.

use serde_json::{Value, json};
use vanish_preview_wire::stream::Note;

/// UTF-16 units of a style change as a line.
const LINE: usize = 2048;

/// What a note is about: "1 selected element, 2 marked regions".
#[must_use]
pub fn note_summary(note: &Note) -> String {
    let elements = u32::try_from(note.element_ids.len()).unwrap_or(u32::MAX);
    let parts = [
        (elements, "selected element"),
        (note.regions, "marked region"),
        (note.strokes, "drawing"),
    ];
    let parts = parts.into_iter().filter(|(count, _)| *count > 0);
    let parts = parts.map(|(count, name)| {
        let plural = if count == 1 { "" } else { "s" };
        format!("{count} {name}{plural}")
    });
    parts.collect::<Vec<_>>().join(", ")
}

/// The names of the fields in [`note_details`].
pub(crate) const NOTE_DETAILS: [&str; 6] = [
    "styleChanges",
    "elements",
    "elementIds",
    "regionCount",
    "strokeCount",
    "styleChangeDetails",
];

/// The fields of the message's record that the agent and the chat read, but nobody edits.
#[must_use]
pub fn note_details(note: &Note) -> Value {
    let changes = note.style_changes.iter().map(|change| {
        let before = match change.previous_value.as_str() {
            "" => "(unset)",
            before => before,
        };
        let line = format!("{}: {before} → {}", change.property, change.value);
        let mut units = 0;
        let kept = line.chars().take_while(|character| {
            units += character.len_utf16();
            units <= LINE
        });
        kept.collect::<String>()
    });
    json!({
        "styleChanges": changes.collect::<Vec<_>>(),
        "elements": note.elements,
        "elementIds": note.element_ids,
        "regionCount": note.regions,
        "strokeCount": note.strokes,
        "styleChangeDetails": note.style_changes,
    })
}
