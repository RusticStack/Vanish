//! A selection of shown Markdown as a copy gives it: Markdown and HTML with its lists, links and
//! bold.

use std::fmt::Write as _;
use std::ops::Range;

use pulldown_cmark::{Alignment, CodeBlockKind, CowStr, Event, LinkType, Tag, html};

use super::shown::{Selected, Shown, inline, title};

/// What a copy puts on the clipboard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Copied {
    pub text: String,
    pub html: String,
}

impl Shown<'_> {
    /// The selection with its form. None inside code, which is copied as it stands.
    #[must_use]
    pub fn copied(&self, selected: Selected) -> Option<Copied> {
        let part = self.source_of(selected);
        let (root, from, to) = self.root(&part);
        if let Some(Tag::CodeBlock(_) | Tag::HtmlBlock) = root {
            return None;
        }
        let in_code = |(event, range): &(Event, Range<usize>)| {
            matches!(event, Event::Code(_)) && range.start <= part.start && range.end >= part.end
        };
        if self.events[from..to].iter().any(in_code) {
            return None;
        }
        let mut writer = Writer {
            shown: self,
            part,
            html: Vec::new(),
        };
        let text = match root {
            Some(Tag::List(first)) => writer.list(from, to, *first),
            Some(Tag::Table(columns)) => writer.table(from, to, columns),
            Some(Tag::TableHead | Tag::TableRow) => {
                writer.html.push(Event::Start(Tag::Table(Vec::new())));
                writer.html.push(Event::Start(Tag::TableRow));
                let cells = writer.cells(from, to).join("\t");
                writer.html.push(Event::End(Tag::TableRow.to_end()));
                writer
                    .html
                    .push(Event::End(Tag::Table(Vec::new()).to_end()));
                cells
            }
            Some(Tag::Item) => writer.blocks(from, to, self.between(from)),
            _ => writer.blocks(from, to, "\n\n"),
        };
        let mut html = String::from("<meta charset=\"utf-8\">");
        html::push_html(&mut html, writer.html.into_iter());
        let text = text.trim().to_owned();
        (!text.is_empty()).then_some(Copied { text, html })
    }

    /// What stands between the blocks of an item: nothing when its words are no paragraph.
    fn between(&self, first: usize) -> &'static str {
        match self.events.get(first) {
            Some((Event::Start(Tag::Paragraph), _)) => "\n\n",
            _ => "\n",
        }
    }

    /// The smallest block with the whole selection, and the events in it.
    fn root(&self, part: &Range<usize>) -> (Option<&Tag<'_>>, usize, usize) {
        let mut root = (None, 0, self.events.len());
        for (at, (event, range)) in self.events.iter().enumerate() {
            if range.start > part.start {
                break;
            }
            if let Event::Start(tag) = event
                && !inline(tag)
                && range.end >= part.end
            {
                root = (Some(tag), at + 1, self.ends[at]);
            }
        }
        root
    }
}

struct Writer<'a> {
    shown: &'a Shown<'a>,
    part: Range<usize>,
    html: Vec<Event<'a>>,
}

impl<'a> Writer<'a> {
    fn selected(&self, range: &Range<usize>) -> bool {
        range.start < self.part.end && range.end > self.part.start
    }

    /// The blocks among some events, and text that stands between them.
    fn blocks(&mut self, from: usize, to: usize, between: &str) -> String {
        let shown = self.shown;
        let mut blocks: Vec<String> = Vec::new();
        let mut at = from;
        while at < to {
            let (event, range) = &shown.events[at];
            match event {
                Event::Start(tag) if !inline(tag) => {
                    let end = shown.ends[at];
                    if self.selected(range) {
                        blocks.push(self.block(tag, range, at + 1, end));
                    }
                    at = end + 1;
                }
                Event::Rule => {
                    if self.selected(range) {
                        blocks.push("---".to_owned());
                        self.html.push(Event::Rule);
                    }
                    at += 1;
                }
                _ => {
                    let mut end = at;
                    while end < to {
                        match &shown.events[end].0 {
                            Event::Start(tag) if !inline(tag) => break,
                            Event::Rule => break,
                            _ => end = shown.ends[end] + 1,
                        }
                    }
                    blocks.push(self.line(at, end));
                    at = end;
                }
            }
        }
        blocks.retain(|block| !block.is_empty());
        blocks.join(between)
    }

    fn block(&mut self, tag: &'a Tag<'a>, range: &Range<usize>, from: usize, to: usize) -> String {
        let shown = self.shown;
        match tag {
            Tag::List(first) => self.list(from, to, *first),
            Tag::Table(columns) => self.table(from, to, columns),
            Tag::CodeBlock(kind) => {
                let mut code = String::new();
                for (event, range) in &shown.events[from..to] {
                    if let Event::Text(text) = event {
                        code.push_str(self.cut(text, range));
                    }
                }
                self.html.push(Event::Start(tag.clone()));
                self.html.push(Event::Text(code.clone().into()));
                self.html.push(Event::End(tag.to_end()));
                // A diagram is shown as a picture, so its source says what it is.
                if matches!(kind, CodeBlockKind::Fenced(language) if &**language == "mermaid") {
                    return shown.source[range.clone()].trim_end().to_owned();
                }
                code.trim_end_matches('\n').to_owned()
            }
            Tag::HtmlBlock => {
                let whole = shown.source[range.clone()].trim_end();
                let mut words = String::new();
                for piece in whole.split('<') {
                    words.push_str(piece.split_once('>').map_or("", |(_, words)| words));
                }
                self.html.push(Event::Start(Tag::Paragraph));
                self.html.push(Event::Text(words.trim().to_owned().into()));
                self.html.push(Event::End(Tag::Paragraph.to_end()));
                whole.to_owned()
            }
            _ => {
                self.html.push(Event::Start(tag.clone()));
                let inside = self.blocks(from, to, "\n\n");
                self.html.push(Event::End(tag.to_end()));
                match tag {
                    Tag::Heading { level, .. } => {
                        format!(
                            "{} {}",
                            "#".repeat(*level as usize),
                            inside.replace('\n', " ")
                        )
                    }
                    Tag::BlockQuote(kind) => {
                        let mut quote = String::new();
                        if let Some(kind) = kind {
                            let _ = writeln!(quote, "> [!{}]", title(*kind).to_uppercase());
                        }
                        for line in inside.lines() {
                            let _ = writeln!(quote, "{}", format!("> {line}").trim_end());
                        }
                        quote.trim_end().to_owned()
                    }
                    Tag::FootnoteDefinition(label) => {
                        format!("[^{label}]: {}", indented(&inside, 4))
                    }
                    _ => inside,
                }
            }
        }
    }

    fn list(&mut self, from: usize, to: usize, first: Option<u64>) -> String {
        let shown = self.shown;
        let mut items: Vec<String> = Vec::new();
        let mut number = first;
        let mut at = from;
        while at < to {
            let (event, range) = &shown.events[at];
            let end = shown.ends[at];
            if matches!(event, Event::Start(Tag::Item)) && self.selected(range) {
                if items.is_empty() {
                    self.html.push(Event::Start(Tag::List(number)));
                }
                let mark = number.map_or_else(|| "- ".to_owned(), |number| format!("{number}. "));
                self.html.push(Event::Start(Tag::Item));
                let words = self.blocks(at + 1, end, shown.between(at + 1));
                self.html.push(Event::End(Tag::Item.to_end()));
                let task = shown.events[at + 1..end]
                    .iter()
                    .take(2)
                    .find_map(|(event, _)| {
                        let Event::TaskListMarker(done) = event else {
                            return None;
                        };
                        Some(if *done { "[x] " } else { "[ ] " })
                    });
                items.push(format!(
                    "{mark}{}{}",
                    task.unwrap_or_default(),
                    indented(&words, mark.len())
                ));
            }
            number = number.map(|number| number + 1);
            at = end + 1;
        }
        if !items.is_empty() {
            self.html.push(Event::End(Tag::List(first).to_end()));
        }
        items.join("\n")
    }

    /// The selected rows; the first of them is the head.
    fn table(&mut self, from: usize, to: usize, columns: &[Alignment]) -> String {
        let shown = self.shown;
        let mut lines: Vec<String> = Vec::new();
        self.html.push(Event::Start(Tag::Table(columns.to_vec())));
        let mut at = from;
        while at < to {
            let end = shown.ends[at];
            if self.selected(&shown.events[at].1) {
                let row = if lines.is_empty() {
                    Tag::TableHead
                } else {
                    Tag::TableRow
                };
                self.html.push(Event::Start(row.clone()));
                let cells = self.cells(at + 1, end);
                self.html.push(Event::End(row.to_end()));
                lines.push(format!("| {} |", cells.join(" | ")));
                if lines.len() == 1 {
                    let rule: Vec<&str> = columns
                        .iter()
                        .map(|column| match column {
                            Alignment::None => "---",
                            Alignment::Left => ":---",
                            Alignment::Center => ":---:",
                            Alignment::Right => "---:",
                        })
                        .collect();
                    lines.push(format!("| {} |", rule.join(" | ")));
                }
            }
            at = end + 1;
        }
        self.html.push(Event::End(Tag::Table(Vec::new()).to_end()));
        lines.join("\n")
    }

    fn cells(&mut self, from: usize, to: usize) -> Vec<String> {
        let shown = self.shown;
        let mut cells = Vec::new();
        let mut at = from;
        while at < to {
            let end = shown.ends[at];
            self.html.push(Event::Start(Tag::TableCell));
            cells.push(self.line(at + 1, end));
            self.html.push(Event::End(Tag::TableCell.to_end()));
            at = end + 1;
        }
        cells
    }

    /// The selected part of a line of text. The source gives the words, so that what was escaped
    /// stays so; marks that the edge of the selection cuts off are written again.
    fn line(&mut self, from: usize, to: usize) -> String {
        let shown = self.shown;
        let source = shown.source;
        let mut out = String::new();
        let mut open: Vec<(&Tag, usize)> = Vec::new();
        let mut at = from;
        while at < to {
            let (event, range) = &shown.events[at];
            let end = shown.ends[at];
            if !matches!(event, Event::End(_)) && !self.selected(range) {
                at = end + 1;
                continue;
            }
            match event {
                Event::Start(tag @ Tag::Image { dest_url, .. }) => {
                    out.push_str(&source[range.clone()]);
                    if is_web(dest_url) {
                        self.html.push(Event::Start(tag.clone()));
                        for (event, _) in &shown.events[at + 1..end] {
                            self.html.push(event.clone());
                        }
                        self.html.push(Event::End(tag.to_end()));
                    }
                    at = end + 1;
                    continue;
                }
                Event::Start(tag) => {
                    out.push_str(opening(tag));
                    open.push((tag, end));
                    if has_html(tag) {
                        self.html.push(Event::Start(tag.clone()));
                    }
                }
                Event::End(_) => {
                    if let Some((tag, _)) = open.pop_if(|(_, end)| *end == at) {
                        out.push_str(&closing(
                            tag,
                            &source[shown.events[at - 1].1.end..range.end],
                        ));
                        if has_html(tag) {
                            self.html.push(Event::End(tag.to_end()));
                        }
                    }
                }
                Event::Text(text) => {
                    let words = self.cut(text, range);
                    let before = source[..range.start].bytes().rev();
                    let slashes = before.take_while(|byte| *byte == b'\\').count();
                    if slashes % 2 == 1
                        && range.start >= self.part.start
                        && words.starts_with(|c: char| c.is_ascii_punctuation())
                    {
                        out.push('\\');
                    }
                    if source.get(range.clone()) == Some(&**text) {
                        out.push_str(words);
                    } else {
                        out.push_str(&source[range.clone()]);
                    }
                    self.html.push(Event::Text(words.into()));
                }
                Event::Code(code) => {
                    let written = &source[range.clone()];
                    let inside = written.find(&**code).unwrap_or_default();
                    let words = if inside == 0 {
                        &**code
                    } else {
                        let start = range.start + inside;
                        self.cut(code, &(start..start + code.len()))
                    };
                    if words.len() == code.len() {
                        out.push_str(written);
                    } else {
                        let _ = write!(out, "`{words}`");
                    }
                    self.html.push(Event::Code(words.into()));
                }
                Event::SoftBreak | Event::HardBreak => {
                    out.push('\n');
                    self.html.push(event.clone());
                }
                Event::InlineHtml(tag) => {
                    out.push_str(tag);
                    if is_plain(tag) {
                        self.html.push(event.clone());
                    }
                }
                Event::InlineMath(_) | Event::DisplayMath(_) | Event::FootnoteReference(_) => {
                    let written = &source[range.clone()];
                    out.push_str(written);
                    self.html.push(Event::Text(written.into()));
                }
                Event::TaskListMarker(_) | Event::Rule | Event::Html(_) => {}
            }
            at += 1;
        }
        out.trim().to_owned()
    }

    /// The selected part of words that stand in the source as they are shown.
    fn cut<'t>(&self, words: &'t CowStr<'a>, range: &Range<usize>) -> &'t str {
        if words.len() != range.len() {
            return words;
        }
        let from = self.part.start.clamp(range.start, range.end) - range.start;
        let to = self.part.end.clamp(range.start, range.end) - range.start;
        words.get(from..to).unwrap_or(words)
    }
}

fn opening(tag: &Tag) -> &'static str {
    match tag {
        Tag::Strong => "**",
        Tag::Emphasis => "*",
        Tag::Strikethrough => "~~",
        Tag::Link {
            link_type: LinkType::Autolink | LinkType::Email,
            ..
        } => "<",
        Tag::Link { .. } => "[",
        _ => "",
    }
}

/// `written`: how the source ends the element.
fn closing(tag: &Tag, written: &str) -> String {
    match tag {
        Tag::Link {
            link_type: LinkType::Autolink | LinkType::Email,
            ..
        } => ">".to_owned(),
        Tag::Link { dest_url, .. } => {
            if written.starts_with("](") {
                written.to_owned()
            } else if dest_url.contains([' ', '(', ')']) {
                format!("](<{dest_url}>)")
            } else {
                format!("]({dest_url})")
            }
        }
        _ => opening(tag).to_owned(),
    }
}

fn is_web(address: &str) -> bool {
    ["http://", "https://", "mailto:"]
        .iter()
        .any(|scheme| address.starts_with(scheme))
}

/// Other programs can do nothing with the address of a file or a chat.
fn has_html(tag: &Tag) -> bool {
    !matches!(tag, Tag::Link { link_type, dest_url, .. } if *link_type != LinkType::Email && !is_web(dest_url))
}

/// Tags without attributes that only say how words look.
fn is_plain(tag: &str) -> bool {
    let name = tag.trim_start_matches("</").trim_start_matches('<');
    let name = name.trim_end_matches('>').trim_end_matches('/').trim();
    [
        "br", "sub", "sup", "kbd", "b", "i", "u", "s", "em", "strong",
    ]
    .contains(&name)
}

/// Lines after the first moved in by `width`.
fn indented(text: &str, width: usize) -> String {
    let mut out = String::with_capacity(text.len());
    for (at, line) in text.split('\n').enumerate() {
        if at > 0 {
            out.push('\n');
            if !line.is_empty() {
                out.extend(std::iter::repeat_n(' ', width));
            }
        }
        out.push_str(line);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::shown::Chip;
    use super::*;

    fn copy(markdown: &str, selected: &str) -> Option<Copied> {
        let shown = Shown::read(markdown, &[], true);
        shown.copied(shown.find(selected, None)?)
    }

    #[track_caller]
    fn text(markdown: &str, selected: &str, expected: &str) {
        let copied = copy(markdown, selected).map(|copied| copied.text);
        assert_eq!(copied.as_deref(), Some(expected), "{markdown:?}");
    }

    const LIST: &str = "Three **steps**:\n\n- read [the guide](https://a.dev/x)\n- run `cargo test`\n  1. wait\n  2. *look*\n- done\n\n## After \\*that\\*\n\nGo on.";

    #[test]
    fn a_selection_keeps_its_form() {
        text(
            LIST,
            "Three steps:\n\n• read the guide\n• run cargo test\n1. wait\n2. look\n• done\n\nAfter *that*",
            "Three **steps**:\n\n- read [the guide](https://a.dev/x)\n- run `cargo test`\n  1. wait\n  2. *look*\n- done\n\n## After \\*that\\*",
        );
        // Marks that the edge cuts off, and items without the mark the copy began behind.
        text(
            LIST,
            "eps:\n\n• read the gui",
            "**eps**:\n\n- read [the gui](https://a.dev/x)",
        );
        text(LIST, "test\n1. wait", "`test`\n1. wait");
        text(
            LIST,
            "guide\n• run cargo test",
            "- [guide](https://a.dev/x)\n- run `cargo test`",
        );
        // One line has no mark of its block.
        text(LIST, "After *that*", "After \\*that\\*");
        text(LIST, "• done", "done");
    }

    #[test]
    fn html_goes_with_it() {
        let copied = copy(LIST, "teps:\n\n• read the guide\n• run cargo").unwrap();
        assert_eq!(
            copied.html,
            "<meta charset=\"utf-8\"><p><strong>teps</strong>:</p>\n<ul>\n<li>read <a href=\"https://a.dev/x\">the guide</a></li>\n<li>run <code>cargo</code></li>\n</ul>\n"
        );
        let local = copy(
            "see [a.ts](C:/x/a.ts) <img src=x onerror=y> now",
            "see a.ts now",
        )
        .unwrap();
        assert_eq!(local.html, "<meta charset=\"utf-8\">see a.ts  now");
        assert_eq!(
            local.text,
            "see [a.ts](C:/x/a.ts) <img src=x onerror=y> now"
        );
    }

    #[test]
    fn code_is_copied_as_it_stands() {
        let markdown = "Run:\n\n```sh\ncargo test\n  --all\n```\n\nThen `a b`.\n\n```mermaid\ngraph TD\n```\n\nEnd";
        assert_eq!(copy(markdown, "cargo test\n--all"), None);
        assert_eq!(copy(markdown, "a b"), None);
        text(
            markdown,
            "Run:\n\ncargo test\n  --all\n\nThen a",
            "Run:\n\ncargo test\n  --all\n\nThen `a`",
        );
        // A diagram is a picture and has no words in a copy.
        text(
            markdown,
            "Then a b.\n\nEnd",
            "Then `a b`.\n\n```mermaid\ngraph TD\n```\n\nEnd",
        );
    }

    #[test]
    fn tables_quotes_and_tasks() {
        let table = "| A | B |\n|:--|--:|\n| **1** | x\\|y |\n| 2 | z |\n";
        text(
            table,
            "1\tx|y\n2\tz",
            "| **1** | x\\|y |\n| :--- | ---: |\n| 2 | z |",
        );
        text(table, "2\tz", "2\tz");
        text(
            "> [!NOTE]\n> one\n>\n> *two*\n\nend",
            "Note\none\n\ntwo\n\nend",
            "> [!NOTE]\n> one\n>\n> *two*\n\nend",
        );
        text("> one\n>\n> *two*", "one\n\ntwo", "one\n\n*two*");
        text("- [x] a\n- [ ] b", "a\nb", "- [x] a\n- [ ] b");
        text("- [x] a\n- [ ] b", "☑ a\n☐ b", "- [x] a\n- [ ] b");
    }

    #[test]
    fn a_chip_gives_what_it_was_made_from() {
        let markdown = "In [rows.rs](src/rows.rs) and `src/a b.rs` it **is**.";
        let chips = [
            Chip {
                source: 3..25,
                label: "rows.rs".into(),
            },
            Chip {
                source: 30..42,
                label: "a b.rs".into(),
            },
        ];
        assert_eq!(&markdown[chips[1].source.clone()], "`src/a b.rs`");
        let shown = Shown::read(markdown, &chips, true);
        let selected = shown
            .find("In [rows.rs](src/rows.rs) and `src/a b.rs` it is", None)
            .unwrap();
        assert_eq!(shown.text(), "In rows.rs and a b.rs it is.");
        assert_eq!(
            shown.copied(selected).unwrap().text,
            "In [rows.rs](src/rows.rs) and `src/a b.rs` it **is**"
        );
    }

    #[test]
    fn of_equal_words_the_nearest_is_meant() {
        let markdown = "- a **yes**\n- b yes\n- c *yes*";
        let shown = Shown::read(markdown, &[], true);
        let at = |near| {
            shown
                .copied(shown.find("yes", Some(near)).unwrap())
                .unwrap()
                .text
        };
        // "• a yes\n• b yes\n• c yes"
        assert_eq!((&*at(4), &*at(12), &*at(20)), ("**yes**", "yes", "*yes*"));
        assert_eq!(shown.find("no", None), None);
    }
}
