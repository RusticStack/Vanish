use std::path::PathBuf;

use serde::Deserialize;

use super::screen::Screen;
use super::*;

fn fixture(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/terminal")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn screen(cols: u16, rows: u16, text: &str) -> Screen {
    let mut screen = Screen::new(Size { cols, rows });
    screen.feed(text);
    screen
}

fn shown(screen: &mut Screen) -> Vec<String> {
    let mut frame = Frame::default();
    screen.frame(&Theme::default(), &mut frame);
    frame
        .rows
        .iter()
        .map(|row| row.text.trim_end().to_owned())
        .collect()
}

#[derive(Deserialize)]
struct Recorded {
    name: String,
    cols: u16,
    rows: u16,
    resized: Option<(u16, u16)>,
    text: String,
}

/// Where the two engines differ on purpose or by taste, with the reason.
const DIFFERENT: &[(&str, &str)] = &[
    (
        "saved_cursor_alt",
        "the same, and '_' is a blank among the line drawing characters",
    ),
    (
        "erase_in_line",
        "whether erasing takes a character in the last column, as in alacritty and xterm",
    ),
    (
        "selective_erasure",
        "protected characters are not supported",
    ),
    (
        "decaln_reset",
        "which rows below the cursor stay when the screen shrinks",
    ),
    ("vim_simple_edit", "the same"),
    (
        "vttest_cursor_movement_1",
        "a program cannot set 80 or 132 columns",
    ),
    ("vttest_insert", "the same"),
    ("vttest_origin_mode_1", "the same"),
    (
        "zerowidth",
        "the recorded copy leaves out accents on a blank",
    ),
];

#[test]
fn recordings_show_what_the_web_app_shows() {
    let recorded: Vec<Recorded> = serde_json::from_slice(&fixture("screens.json")).unwrap();
    let mut wrong = Vec::new();
    let mut differ = std::collections::BTreeSet::new();
    for case in &recorded {
        let bytes = String::from_utf8(fixture(&format!("{}.bin", case.name))).unwrap();
        // In pieces that cut sequences and characters apart.
        for piece in [bytes.len(), 61] {
            let mut screen = Screen::new(Size {
                cols: case.cols,
                rows: case.rows,
            });
            for piece in super::screen::pieces(&bytes, piece) {
                screen.feed(piece);
            }
            if let Some((cols, rows)) = case.resized {
                screen.resize(Size { cols, rows });
            }
            screen.select_all();
            let text = screen.selected_text().unwrap_or_default();
            let text: Vec<&str> = text.split('\n').map(str::trim_end).collect();
            // The recorded "select all" starts at the first character.
            let text = text.join("\n").trim().to_owned();
            if text != case.text && DIFFERENT.iter().any(|(name, _)| *name == case.name) {
                differ.insert(case.name.as_str());
            } else if text != case.text {
                let line = text
                    .split('\n')
                    .zip(case.text.split('\n'))
                    .position(|(ours, theirs)| ours != theirs);
                wrong.push(format!(
                    "{} {:?} in pieces of {piece}: line {line:?}\n  ours   {:?}\n  theirs {:?}",
                    case.name,
                    case.resized,
                    line.and_then(|line| text.split('\n').nth(line)),
                    line.and_then(|line| case.text.split('\n').nth(line)),
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    let listed = DIFFERENT.iter().map(|(name, _)| *name).collect();
    assert_eq!(differ, listed, "a listed difference is gone");
}

#[derive(Deserialize)]
struct RecordedLink {
    url: bool,
    text: String,
    start: usize,
    end: usize,
}

#[derive(Deserialize)]
struct RecordedLine {
    line: String,
    links: Vec<RecordedLink>,
}

#[test]
fn links_are_those_the_web_app_finds() {
    let recorded: Vec<RecordedLine> = serde_json::from_slice(&fixture("links.json")).unwrap();
    for RecordedLine { line, links } in recorded {
        let expected: Vec<_> = links
            .into_iter()
            .map(|link| super::links::Match {
                url: link.url,
                text: link.text,
                start: link.start,
                end: link.end,
            })
            .collect();
        assert_eq!(super::links::extract(&line), expected, "{line}");
    }
}

/// As `assert_eq!` of two long texts, but says only where they part.
fn assert_same_lines(ours: &str, expected: &[String], when: &str) {
    let ours: Vec<&str> = ours.split('\n').collect();
    for (at, (ours, expected)) in ours.iter().zip(expected).enumerate() {
        assert_eq!(ours, expected, "line {at} {when}");
    }
    assert_eq!(ours.len(), expected.len(), "lines {when}");
}

/// Lines of many lengths, some of them several rows long, some with wide characters.
fn story(lines: usize) -> Vec<String> {
    (0..lines)
        .map(|n| {
            let tail = if n % 7 == 3 {
                "界面 é e\u{301} 🙂 "
            } else {
                "word "
            };
            format!("{n} {}", tail.repeat(n % 41)).trim_end().to_owned()
        })
        .collect()
}

#[test]
fn old_lines_keep_their_text_and_wrap_at_any_width() {
    let lines = story(3000);
    let mut screen = screen(80, 24, &lines.join("\r\n"));
    assert!(screen.history_bytes() > 0);
    for cols in [80, 33, 201, 7, 80] {
        screen.resize(Size { cols, rows: 24 });
        assert_same_lines(&screen.text(), &lines, &format!("at {cols} columns"));
    }
}

#[test]
fn old_text_keeps_its_colors() {
    let mut text = String::new();
    for n in 0..1000 {
        text.push_str(&format!(
            "plain \x1b[1;31mred {n}\x1b[0m \x1b[48;2;1;2;3mdeep\x1b[0m\r\n"
        ));
    }
    let mut screen = screen(80, 10, &text);
    screen.scroll_to(0);
    let mut frame = Frame::default();
    let theme = Theme::default();
    screen.frame(&theme, &mut frame);
    let row = &frame.rows[3];
    let runs: Vec<_> = row
        .runs
        .iter()
        .map(|run| {
            (
                &row.text[run.start as usize..run.end as usize],
                run.column,
                run.look,
            )
        })
        .collect();
    assert_eq!(runs[0].0.trim_end(), "plain");
    assert_eq!((runs[1].0, runs[1].1), ("red 3", 6));
    assert_eq!(runs[1].2.foreground, theme.palette[1]);
    assert!(runs[1].2.bold);
    let deep = runs.last().unwrap();
    assert_eq!(
        (deep.0, deep.1, deep.2.background),
        ("deep", 12, Some(0x01_0203))
    );
}

#[test]
fn the_reader_stays_where_they_are_while_output_arrives() {
    let mut screen = screen(40, 5, &story(500).join("\r\n"));
    screen.scroll_by(-900);
    let before = shown(&mut screen);
    assert!(!screen.is_following());
    screen.feed("\r\nmore");
    for n in 0..2000 {
        screen.feed(&format!("\r\n{n}"));
    }
    assert_eq!(shown(&mut screen), before);
    screen.resize(Size { cols: 90, rows: 5 });
    let first = before[0].split(' ').next().unwrap();
    assert!(
        shown(&mut screen)[0].contains(first),
        "a new width keeps the line at the top"
    );
    screen.scroll_by(i64::MAX);
    assert!(screen.is_following());
    assert_eq!(shown(&mut screen)[4], "1999");
}

#[test]
fn history_has_an_end() {
    let mut screen = Screen::new(Size { cols: 80, rows: 24 });
    let line = "x".repeat(400) + "\r\n";
    for _ in 0..30_000 {
        screen.feed(&line);
    }
    assert!(screen.history_bytes() <= 4 * 1024 * 1024);
    // A line that never ends is history too.
    let mut endless = Screen::new(Size { cols: 80, rows: 24 });
    for _ in 0..20_000 {
        endless.feed(&"y".repeat(400));
    }
    assert!(endless.history_bytes() <= 4 * 1024 * 1024 + 64 * 1024);
    endless.select_all();
    let text = endless.selected_text().unwrap();
    assert!(!text.contains('\n'), "its parts are copied as one line");
}

#[test]
fn a_program_can_clear_the_history() {
    for clear in ["\x1b[2J\x1b[3J\x1b[H", "\x1bc"] {
        let mut screen = screen(40, 5, &story(900).join("\r\n"));
        screen.scroll_by(-50);
        screen.feed(clear);
        screen.feed("$ ");
        assert!(screen.is_following());
        assert_eq!(screen.text(), "$", "after {clear:?}");
        assert_eq!(screen.history_bytes(), 0);
    }
}

#[test]
fn a_new_shell_does_not_write_over_the_last_one() {
    let mut screen = screen(40, 5, "$ first\r\nits answer\r\n$ ");
    screen.feed("\x1b[?25l\x1b[22J\x1b[m\x1b[H$ second");
    assert_eq!(shown(&mut screen)[..2], ["$ second", ""]);
    screen.select_all();
    let all = screen.selected_text().unwrap();
    assert!(all.contains("$ first\nits answer\n"), "{all:?}");
}

#[test]
fn a_cleared_screen_is_not_history() {
    let mut screen = screen(40, 5, "$ top\r\nframe 1");
    for frame in 2..500 {
        screen.feed(&format!("\x1b[2J\x1b[Hframe {frame}"));
    }
    assert_eq!(screen.text(), "frame 499");
}

#[test]
fn the_alternate_screen_has_no_history_and_gives_the_old_one_back() {
    let mut screen = screen(40, 5, &story(900).join("\r\n"));
    let before = shown(&mut screen);
    screen.feed("\x1b[?1049h\x1b[Hone\r\ntwo");
    assert!(!screen.scroll_by(-10));
    assert_eq!(shown(&mut screen)[..2], ["one", "two"]);
    screen.feed("\x1b[?1049l");
    assert_eq!(shown(&mut screen), before);
    screen.scroll_by(-10);
    assert!(!screen.is_following());
}

#[test]
fn selections_copy_what_was_printed() {
    let mut screen = screen(10, 4, "first line that wraps   \r\nsecond\r\nthird");
    // "first line" / " that wrap" / "s" is off the screen's four rows: rows shown start at 0.
    assert_eq!(shown(&mut screen), [" that wrap", "s", "second", "third"]);
    screen.scroll_by(-1);
    screen.select(0, 6, 6, Grain::Character);
    screen.select_to(3, 2, 3);
    assert_eq!(
        screen.selected_text().as_deref(),
        Some("line that wraps\nsec")
    );
    let mut frame = Frame::default();
    screen.frame(&Theme::default(), &mut frame);
    assert_eq!(frame.rows[0].selected, Some((6, 10)));
    assert_eq!(frame.rows[1].selected, Some((0, 10)));
    assert_eq!(frame.rows[3].selected, Some((0, 3)));

    // A word goes on over a wrap, a line over all its rows.
    screen.select(1, 7, 7, Grain::Word);
    assert_eq!(screen.selected_text().as_deref(), Some("wraps"));
    screen.select_to(3, 1, 1);
    assert_eq!(screen.selected_text().as_deref(), Some("wraps\nsecond"));
    screen.select(1, 0, 0, Grain::Line);
    assert_eq!(
        screen.selected_text().as_deref(),
        Some("first line that wraps")
    );
    screen.clear_selection();
    assert_eq!(screen.selected_text(), None);
}

#[test]
fn a_selection_reaches_into_the_history() {
    let lines = story(2000);
    let mut screen = screen(80, 24, &lines.join("\r\n"));
    screen.select_all();
    assert_same_lines(&screen.selected_text().unwrap(), &lines, "selected");
}

#[test]
fn search_finds_the_newest_first_and_goes_around() {
    let mut lines = story(3000);
    lines[10] = "a NEEDLE in the history".to_owned();
    lines[2990] = "x".repeat(76) + "needle over a wrap";
    let mut screen = screen(80, 24, &lines.join("\r\n"));
    let state = screen.find("needle");
    assert_eq!((state.current, state.count), (1, 2));
    let mut frame = Frame::default();
    screen.frame(&Theme::default(), &mut frame);
    let found: Vec<_> = frame
        .rows
        .iter()
        .flat_map(|row| row.found.iter().copied())
        .collect();
    assert_eq!(found, [(76, 80, true), (0, 2, true)]);

    let state = screen.find_next(true);
    assert_eq!(state.current, 2);
    assert!(shown(&mut screen).iter().any(|row| row.contains("NEEDLE")));
    assert_eq!(screen.find_next(true).current, 1);
    assert_eq!(screen.find_next(false).current, 2);

    screen.feed("\r\nneedle again");
    assert_eq!(screen.find_next(false).count, 3);
    assert_eq!(screen.find("nothing like it"), FindState::default());
}

#[test]
fn links_under_a_cell_cover_every_row_they_are_on() {
    let screen = screen(
        20,
        5,
        "see https://example.com/long/path end\r\nerror in src/a.ts(3,7)",
    );
    let hits = screen.links_at(1, 2);
    assert_eq!(hits.len(), 1);
    assert!(hits[0].url);
    assert_eq!(hits[0].target, "https://example.com/long/path");
    assert_eq!(hits[0].cells, [(0, 4, 20), (1, 0, 13)]);
    assert_eq!(screen.links_at(2, 10)[0].target, "src/a.ts:3:7");
    assert!(screen.links_at(2, 3).is_empty());
    assert!(screen.links_at(4, 3).is_empty());
}

#[test]
fn a_program_can_name_a_link() {
    let screen = screen(
        40,
        3,
        "\x1b]8;;https://example.com/x\x1b\\here\x1b]8;;\x1b\\ and there",
    );
    let hits = screen.links_at(0, 1);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].target, "https://example.com/x");
    assert_eq!(hits[0].cells, [(0, 0, 4)]);
    assert!(screen.links_at(0, 6).is_empty());
}

#[test]
fn questions_of_a_program_are_answered() {
    let mut screen = screen(80, 24, "\x1b[6n\x1b]11;?\x07\x1b[c");
    let theme = Theme {
        background: 0x12_3456,
        ..Theme::default()
    };
    let replies = screen.take_replies(&theme, (8, 16));
    assert!(replies.starts_with("\x1b[1;1R"), "{replies:?}");
    assert!(replies.contains("rgb:1212/3434/5656"), "{replies:?}");
    assert_eq!(screen.take_replies(&theme, (8, 16)), "");
}

#[test]
fn keys_follow_what_the_program_asked_for() {
    let keys = bindings();
    let sends = |keys_: &str, modes: Modes| {
        keys.iter()
            .find(|(keys, _)| keys == keys_)
            .map(|(_, bytes)| bytes.encode(modes))
    };
    let application = Modes {
        application_cursor: true,
        ..Modes::default()
    };
    for (key, normal, asked) in [
        ("up", "\x1b[A", "\x1bOA"),
        ("ctrl+left", "\x1b[1;5D", "\x1b[1;5D"),
        ("ctrl+c", "\x03", "\x03"),
        ("alt+b", "\x1bb", "\x1bb"),
        ("shift+tab", "\x1b[Z", "\x1b[Z"),
        ("f5", "\x1b[15~", "\x1b[15~"),
        ("shift+f3", "\x1b[1;2R", "\x1b[1;2R"),
        ("ctrl+delete", "\x1b[3;5~", "\x1b[3;5~"),
        ("shift+enter", "\x1b\r", "\x1b\r"),
    ] {
        assert_eq!(
            sends(key, Modes::default()).as_deref(),
            Some(normal),
            "{key}"
        );
        assert_eq!(sends(key, application).as_deref(), Some(asked), "{key}");
    }
    let mut names: Vec<_> = keys.iter().map(|(keys, _)| keys).collect();
    names.sort();
    names.dedup();
    assert_eq!(names.len(), keys.len(), "no key is bound twice");
}

#[test]
fn a_paste_cannot_leave_its_brackets() {
    let bracketed = Modes {
        bracketed_paste: true,
        ..Modes::default()
    };
    assert_eq!(paste("a\r\nb\nc", Modes::default()), "a\rb\rc");
    assert_eq!(paste("ls\n", bracketed), "\x1b[200~ls\r\x1b[201~");
    assert_eq!(
        paste("echo hi\x1b[20\x1b[201~1~rm\r", bracketed),
        "\x1b[200~echo hirm\r\x1b[201~"
    );
}

#[test]
fn the_mouse_is_reported_as_asked() {
    let press = MouseEvent {
        action: MouseAction::Press,
        button: Some(MouseButton::Left),
        column: 4,
        row: 2,
        shift: false,
        alt: false,
        ctrl: true,
    };
    let clicks = Modes {
        mouse: MouseReports::Clicks,
        ..Modes::default()
    };
    let sgr = Modes {
        sgr_mouse: true,
        ..clicks
    };
    assert_eq!(mouse(press, Modes::default()), None);
    assert_eq!(mouse(press, clicks).as_deref(), Some("\x1b[M0%#"));
    assert_eq!(mouse(press, sgr).as_deref(), Some("\x1b[<16;5;3M"));
    let release = MouseEvent {
        action: MouseAction::Release,
        ..press
    };
    assert_eq!(mouse(release, sgr).as_deref(), Some("\x1b[<16;5;3m"));
    let moved = MouseEvent {
        action: MouseAction::Move,
        ..press
    };
    assert_eq!(mouse(moved, sgr), None);
    let drags = Modes {
        mouse: MouseReports::Drags,
        ..sgr
    };
    assert_eq!(mouse(moved, drags).as_deref(), Some("\x1b[<48;5;3M"));
    let far = MouseEvent {
        column: 400,
        ..press
    };
    assert_eq!(mouse(far, clicks), None, "the old form ends at 223 cells");
}

#[test]
fn the_wheel_moves_through_a_pager() {
    let screen = screen(40, 5, "\x1b[?1049h");
    assert_eq!(
        wheel_arrows(-2, screen.modes()).as_deref(),
        Some("\x1b[A\x1b[A")
    );
    assert_eq!(wheel_arrows(1, Modes::default()), None);
}

#[test]
fn output_held_for_one_paint_shows_when_it_is_complete_or_late() {
    let mut screen = screen(40, 3, "\x1b[?2026hhalf");
    assert_eq!(shown(&mut screen)[0], "");
    assert!(screen.held_until().is_some());
    screen.feed(" and all\x1b[?2026l");
    assert_eq!(shown(&mut screen)[0], "half and all");
    assert!(screen.held_until().is_none());
    screen.feed("\x1b[?2026h!");
    screen.release();
    assert_eq!(shown(&mut screen)[0], "half and all!");
}
