//! The file a project brings along, as far as the settings pages read it.

use vanish_contracts::VanishProjectFile;

/// Its name at the root of a project.
pub const FILE_NAME: &str = "vanish.json";

/// Reads the file's text; none when it is not one the server accepts.
#[must_use]
pub fn read(text: &str) -> Option<VanishProjectFile> {
    serde_json::from_str(&plain(text)).ok()
}

/// Without comments and trailing commas, which people write in such files.
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    // Written once something other than the end of its list follows.
    let mut comma = false;
    let mut letters = text.trim_start_matches('\u{feff}').chars().peekable();
    while let Some(letter) = letters.next() {
        match letter {
            '/' if letters.next_if_eq(&'/').is_some() => {
                while letters.next_if(|letter| *letter != '\n').is_some() {}
            }
            '/' if letters.next_if_eq(&'*').is_some() => {
                let mut star = false;
                for letter in letters.by_ref() {
                    if star && letter == '/' {
                        break;
                    }
                    star = letter == '*';
                }
            }
            _ if letter.is_ascii_whitespace() => out.push(letter),
            _ => {
                if comma && !matches!(letter, '}' | ']') {
                    out.push(',');
                }
                comma = letter == ',';
                if comma {
                    continue;
                }
                out.push(letter);
                if letter == '"' {
                    let mut escaped = false;
                    for letter in letters.by_ref() {
                        out.push(letter);
                        if letter == '"' && !escaped {
                            break;
                        }
                        escaped = letter == '\\' && !escaped;
                    }
                }
            }
        }
    }
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn comments_and_trailing_commas_are_left_out_and_texts_are_not_touched() {
        let file = read(
            "\u{feff}{ // actions\n \"scripts\": [ { \"name\": \"Dev\", \"command\": \"echo \\\"//,]\\\" /* no */\", }, /* last */ ],\n}",
        )
        .unwrap();
        let scripts = file.scripts.unwrap();
        assert_eq!(scripts[0].command, "echo \"//,]\" /* no */");
        assert!(read("{ \"scripts\": [,, ] }").is_none());
        assert!(read("{").is_none());
    }
}
