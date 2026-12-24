//! The notices of what Vanish is built from. `scripts/licenses.mjs` writes the file.

use std::sync::LazyLock;

use nsh_core::prelude::*;
use serde_json::Value;

/// A part that Vanish is built from.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct LicenseRow {
    /// Names it for `text`.
    pub key: String,
    /// Its name.
    pub name: String,
    /// Its version, if it has one.
    pub version: String,
    /// The short name of its license.
    pub license: String,
    /// Where its source is.
    pub url: String,
    /// What uses it: "App", "Server" or both.
    pub parts: String,
}

/// What a search found.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct LicenseList {
    /// By name.
    pub rows: Vec<LicenseRow>,
    /// How many there are without the search.
    pub total: u32,
}

struct Notices {
    /// With the place of the text in `texts`.
    rows: Vec<(LicenseRow, usize)>,
    /// Many parts share one.
    texts: Vec<String>,
}

static NOTICES: LazyLock<Notices> = LazyLock::new(|| {
    read(include_str!("licenses.json")).unwrap_or(Notices {
        rows: Vec::new(),
        texts: Vec::new(),
    })
});

fn read(file: &str) -> Option<Notices> {
    let file: Value = serde_json::from_str(file).ok()?;
    let row = |row: &Value| {
        let field = |name: &str| row[name].as_str().unwrap_or_default().to_owned();
        let parts = row["parts"].as_array().into_iter().flatten();
        let parts: Vec<&str> = parts
            .map(|part| if part == "app" { "App" } else { "Server" })
            .collect();
        let shown = LicenseRow {
            key: format!("{} {}", field("name"), field("version")),
            name: field("name"),
            version: field("version"),
            license: field("license"),
            url: field("url"),
            parts: parts.join(", "),
        };
        let text = usize::try_from(row["text"].as_u64()?).ok()?;
        Some((shown, text))
    };
    Some(Notices {
        rows: file["rows"].as_array()?.iter().filter_map(row).collect(),
        texts: file["texts"]
            .as_array()?
            .iter()
            .filter_map(|text| text.as_str().map(str::to_owned))
            .collect(),
    })
}

/// The notices of what Vanish is built from.
#[module]
pub struct Licenses;

#[module]
impl Licenses {
    /// The parts whose name or license has the text.
    pub fn find(query: String) -> LicenseList {
        let query = query.trim().to_lowercase();
        let rows = &NOTICES.rows;
        LicenseList {
            rows: rows
                .iter()
                .map(|(row, _)| row)
                .filter(|row| {
                    row.name.to_lowercase().contains(&query)
                        || row.license.to_lowercase().contains(&query)
                })
                .cloned()
                .collect(),
            total: u32::try_from(rows.len()).unwrap_or(u32::MAX),
        }
    }

    /// The whole notice of a part.
    pub fn text(key: String) -> String {
        let mut rows = NOTICES.rows.iter();
        rows.find(|(row, _)| row.key == key)
            .and_then(|(_, text)| NOTICES.texts.get(*text))
            .cloned()
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_part_has_a_notice() {
        assert!(NOTICES.rows.len() > 100);
        for (row, text) in &NOTICES.rows {
            assert!(
                NOTICES
                    .texts
                    .get(*text)
                    .is_some_and(|text| !text.is_empty()),
                "{} has no notice",
                row.key
            );
        }
    }
}
