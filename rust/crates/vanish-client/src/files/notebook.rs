//! A Jupyter notebook as its cells and the outputs saved with them. Nothing in it is ever run.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value};

/// More cells than this are not shown as a notebook.
const CELLS: usize = 500;
/// The longest text of one cell or output, in bytes.
const TEXT: usize = 256_000;
/// The largest picture of an output, in letters of its Base64.
const PICTURE: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notebook {
    /// The name of the language of its code, `text` when it does not say.
    pub language: String,
    pub cells: Vec<Cell>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CellKind {
    Markdown,
    Code,
    Raw,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cell {
    pub kind: CellKind,
    pub source: String,
    pub outputs: Vec<Output>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Output {
    Text(String),
    /// Where to load a picture that is in the notebook.
    Picture(String),
}

/// A text of the format: one string, or its lines.
fn text(value: Option<&Value>, limit: usize) -> String {
    let mut text = match value {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(lines)) => lines.iter().filter_map(Value::as_str).collect(),
        _ => String::new(),
    };
    if text.len() > limit {
        text.truncate(text.floor_char_boundary(limit));
        text.push('…');
    }
    text
}

/// Text as a terminal leaves it: without colors, and a line that was written over only as its
/// last state.
fn plain(text: &str) -> String {
    static CODES: LazyLock<Option<Regex>> =
        LazyLock::new(|| Regex::new(r"\x1b\[[0-9;?]*[ -/]*[@-~]").ok());
    let text = match &*CODES {
        Some(codes) => codes.replace_all(text, ""),
        None => text.into(),
    };
    let last = |line: &str| {
        let line = line.trim_end_matches('\r');
        line.rsplit('\r').next().unwrap_or(line).to_owned()
    };
    text.split('\n').map(last).collect::<Vec<_>>().join("\n")
}

fn picture(data: &Map<String, Value>) -> Option<String> {
    for kind in ["image/png", "image/jpeg", "image/gif", "image/webp"] {
        if let Some(value) = data.get(kind) {
            let mut code = text(Some(value), PICTURE);
            code.retain(|letter| !letter.is_whitespace());
            if !code.is_empty() && !code.ends_with('…') {
                return Some(format!("data:{kind};base64,{code}"));
            }
        }
    }
    let drawing = text(data.get("image/svg+xml"), PICTURE);
    let drawing = drawing.trim();
    if drawing.is_empty() || drawing.ends_with('…') {
        return None;
    }
    Some(format!(
        "data:image/svg+xml;charset=utf-8,{}",
        escaped(drawing)
    ))
}

/// Text inside an address: all but letters and digits as `%` codes.
fn escaped(text: &str) -> String {
    use std::fmt::Write as _;
    let mut address = String::with_capacity(text.len() * 2);
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() {
            address.push(char::from(byte));
        } else {
            _ = write!(address, "%{byte:02X}");
        }
    }
    address
}

fn words(output: &Map<String, Value>) -> String {
    let empty = Map::new();
    let data = output
        .get("data")
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    for kind in ["text/plain", "text/markdown"] {
        let words = plain(&text(data.get(kind), TEXT));
        if !words.trim().is_empty() {
            return words;
        }
    }
    let direct = plain(&text(output.get("text"), TEXT));
    if !direct.trim().is_empty() {
        return direct;
    }
    // The frames of a trace may lack the line break at their end.
    let trace = output.get("traceback").and_then(Value::as_array);
    let frames = trace.into_iter().flatten().filter_map(Value::as_str);
    let trace: Vec<String> = frames
        .map(|frame| plain(frame.trim_end_matches('\n')))
        .collect();
    if !trace.is_empty() {
        return trace.join("\n");
    }
    let parts = ["ename", "evalue"].map(|key| plain(&text(output.get(key), TEXT)));
    let said: Vec<&str> = parts
        .iter()
        .map(String::as_str)
        .filter(|part| !part.trim().is_empty())
        .collect();
    if !said.is_empty() {
        return said.join(": ");
    }
    if data.contains_key("text/html") {
        return "This output is a web page and is not shown.".to_owned();
    }
    String::new()
}

fn outputs(cell: &Map<String, Value>) -> Vec<Output> {
    let mut shown: Vec<Output> = Vec::new();
    // Consecutive pieces of one stream are one text.
    let mut stream: Option<(String, String)> = None;
    let mut end = |stream: &mut Option<(String, String)>, shown: &mut Vec<Output>| {
        if let Some((_, written)) = stream.take() {
            shown.push(Output::Text(plain(&written)));
        }
    };
    let list = cell.get("outputs").and_then(Value::as_array);
    for output in list.into_iter().flatten().filter_map(Value::as_object) {
        if output.get("output_type").and_then(Value::as_str) == Some("stream") {
            let name = text(output.get("name"), 40);
            let piece = text(output.get("text"), TEXT);
            match &mut stream {
                Some((open, written)) if *open == name && written.len() < TEXT => {
                    written.push_str(&piece)
                }
                _ => {
                    end(&mut stream, &mut shown);
                    stream = Some((name, piece));
                }
            }
            continue;
        }
        end(&mut stream, &mut shown);
        let data = output.get("data").and_then(Value::as_object);
        shown.push(match data.and_then(picture) {
            Some(address) => Output::Picture(address),
            None => Output::Text(words(output)),
        });
    }
    end(&mut stream, &mut shown);
    shown.retain(|output| !matches!(output, Output::Text(text) if text.trim().is_empty()));
    shown
}

fn language(notebook: &Map<String, Value>) -> String {
    let metadata = notebook.get("metadata");
    let kernel = metadata.and_then(|data| data.get("kernelspec"));
    let said = [
        metadata.and_then(|data| data.pointer("/language_info/name")),
        kernel.and_then(|kernel| kernel.get("language")),
    ];
    let said = said
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .find(|name| !name.is_empty());
    let name = kernel
        .and_then(|kernel| kernel.get("name"))
        .and_then(Value::as_str);
    let name = name.unwrap_or_default().to_lowercase();
    let guessed = match name.as_str() {
        "python3" => "python",
        name if name == "julia" || name.starts_with("julia-") => "julia",
        _ => "",
    };
    let clean = |letter: &char| letter.is_ascii_alphanumeric() || "+#-".contains(*letter);
    let language: String = said
        .unwrap_or(guessed)
        .chars()
        .filter(clean)
        .take(40)
        .collect();
    if language.is_empty() {
        "text".to_owned()
    } else {
        language
    }
}

/// The cells of a notebook of format 4. `None`: it is no such notebook, or too long to show.
#[must_use]
pub fn parse(source: &str) -> Option<Notebook> {
    let notebook: Value = serde_json::from_str(source).ok()?;
    let notebook = notebook.as_object()?;
    let cells = notebook.get("cells")?.as_array()?;
    if notebook.get("nbformat").and_then(Value::as_u64) != Some(4) || cells.len() > CELLS {
        return None;
    }
    let cells = cells.iter().filter_map(Value::as_object).map(|cell| Cell {
        kind: match cell.get("cell_type").and_then(Value::as_str) {
            Some("markdown") => CellKind::Markdown,
            Some("code") => CellKind::Code,
            _ => CellKind::Raw,
        },
        source: text(cell.get("source"), TEXT),
        outputs: outputs(cell),
    });
    Some(Notebook {
        language: language(notebook),
        cells: cells.collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_notebook_gives_its_cells_and_what_they_printed() {
        let source = serde_json::json!({
            "nbformat": 4,
            "metadata": { "kernelspec": { "name": "python3" } },
            "cells": [
                { "cell_type": "markdown", "source": ["# Tides\n", "By hour."] },
                { "cell_type": "code", "source": "plot()", "outputs": [
                    { "output_type": "stream", "name": "stdout", "text": "10%\r100%\n" },
                    { "output_type": "stream", "name": "stdout", "text": ["\u{1b}[32mdone\u{1b}[0m\n"] },
                    { "output_type": "display_data", "data": { "image/png": "iVBO\nRw0K", "text/plain": "<Figure>" } },
                    { "output_type": "execute_result", "data": { "text/html": "<b>1</b>", "text/plain": ["1"] } },
                    { "output_type": "error", "ename": "ValueError", "evalue": "no tide", "traceback": [] },
                ] },
                { "cell_type": "raw", "source": "as it is" },
            ],
        });
        let notebook = parse(&source.to_string()).unwrap();
        assert_eq!(notebook.language, "python");
        assert_eq!(notebook.cells[0].kind, CellKind::Markdown);
        assert_eq!(notebook.cells[0].source, "# Tides\nBy hour.");
        assert_eq!(
            notebook.cells[1].outputs,
            [
                Output::Text("100%\ndone\n".to_owned()),
                Output::Picture("data:image/png;base64,iVBORw0K".to_owned()),
                Output::Text("1".to_owned()),
                Output::Text("ValueError: no tide".to_owned()),
            ]
        );
        assert_eq!(notebook.cells[2].kind, CellKind::Raw);
    }

    #[test]
    fn what_is_no_notebook_stays_text() {
        assert_eq!(parse("{\"nbformat\": 3, \"cells\": []}"), None);
        assert_eq!(parse("{\"nbformat\": 4, \"cells\": ["), None);
    }
}
