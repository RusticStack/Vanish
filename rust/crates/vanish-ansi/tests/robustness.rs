//! Arbitrary output neither panics nor grows the screen without bound.

use vanish_ansi::{MAX_SPANS, TerminalOutput, TerminalScreen, lines, normalize, plain_text};

/// xorshift64*
struct Random(u64);

impl Random {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 32) as usize % limit
    }
}

const PIECES: &[&str] = &[
    "\x1b",
    "\x1b[",
    "\x1b]",
    "\x1bP",
    "\x1b#",
    "\x1b(",
    "\x1b7",
    "\x1b8",
    "\x1bM",
    "\x1bc",
    "[",
    "\\",
    ";",
    ":",
    "?",
    " ",
    "0",
    "1",
    "2",
    "5",
    "38",
    "48",
    "999999999",
    "99999999999999999999999",
    "A",
    "B",
    "C",
    "D",
    "E",
    "F",
    "G",
    "H",
    "I",
    "J",
    "K",
    "L",
    "M",
    "P",
    "S",
    "T",
    "X",
    "Z",
    "@",
    "`",
    "a",
    "b",
    "d",
    "e",
    "f",
    "m",
    "s",
    "u",
    "\n",
    "\n",
    "\r",
    "\t",
    "\x08",
    "\x07",
    "\0",
    "\x18",
    "\x7f",
    "\u{85}",
    "\u{9b}",
    "\u{9d}",
    "\u{9c}",
    "é",
    "\u{301}",
    "进",
    "😀",
    "👍",
    "\u{1F3FD}",
    "\u{1F1FA}",
    "\u{200D}",
    "\u{FE0F}",
    "\u{17D8}",
    "word ",
];

fn soup(random: &mut Random) -> String {
    if random.below(4) == 0 {
        let bytes: Vec<u8> = (0..random.below(200))
            .map(|_| random.below(256) as u8)
            .collect();
        return String::from_utf8_lossy(&bytes).into_owned();
    }
    (0..random.below(120))
        .map(|_| PIECES[random.below(PIECES.len())])
        .collect()
}

fn units(text: &str) -> usize {
    text.encode_utf16().count()
}

#[test]
fn random_output_stays_within_the_tail() {
    let mut random = Random(0x9E37_79B9_7F4A_7C15);
    for round in 0..3_000 {
        let max = [0, 1, 2, 5, 16, 100, 1_000, 65_536, usize::MAX][random.below(9)];
        let mut output = TerminalOutput::with_tail_chars(max);
        for _ in 0..random.below(30) {
            let chunk = soup(&mut random);
            // A repeated chunk reaches the long lines and run limits that short ones miss.
            if random.below(50) == 0 {
                output.append(&chunk.repeat(1 + random.below(300)));
            } else {
                output.append(&chunk);
            }
            // The one addition past the budget is the escape that keeps a cut line's color.
            assert!(
                units(output.text()) <= max.saturating_add(52),
                "round {round}"
            );
        }
        let resumed = output.screen().resume_text();
        let mut viewer = TerminalOutput::with_tail_chars(max);
        viewer.append(&resumed);
        viewer.append(&soup(&mut random));
        for line in lines(output.text(), random.below(20)) {
            for span in line {
                assert!(!span.text.contains('\n'));
                plain_text(&span.text);
            }
        }
        plain_text(&soup(&mut random));
    }
}

/// The resume text holds everything a screen keeps, so its length bounds the screen.
fn assert_bounded(screen: &TerminalScreen) {
    let kept = screen.resume_text().len();
    assert!(kept < 1 << 20, "{kept} bytes kept");
    assert!(screen.format().text.len() < 1 << 19);
}

#[test]
fn floods_stay_bounded() {
    let floods = [
        "\n".repeat(1_000_000),
        "\x1b[31mx\x1b[32my".repeat(100_000),
        "\x1b[31mx\n".repeat(100_000),
        "\u{301}".repeat(500_000),
        "x".repeat(2_000_000),
        "\x1b[999999999Cx\x1b[B".repeat(2_000),
        "a\r\x1b[999999999@\x1b[999999999b".repeat(100),
        format!("\x1b]0;{}", "t".repeat(1_000_000)),
        format!("\x1b[{}", "1;".repeat(500_000)),
    ];
    for flood in floods {
        let mut whole = TerminalScreen::default();
        whole.append(&flood);
        assert_bounded(&whole);
        let mut pieces = TerminalScreen::default();
        let characters: Vec<char> = flood.chars().collect();
        for chunk in characters.chunks(4_096) {
            pieces.append(&chunk.iter().collect::<String>());
        }
        assert_bounded(&pieces);
    }
    assert!(normalize(&"\x1b[31mx\x1b[32my".repeat(100_000)).truncated);
    assert!(lines(&"\x1b[0;31mx\x1b[0;32my".repeat(10_000), MAX_SPANS).len() == 1);
}

/// `cargo test --release -p vanish-ansi --test robustness -- --ignored --nocapture`
#[test]
#[ignore = "a measurement, not a check"]
fn append_speed() {
    let plain: String = (0..200_000)
        .map(|i| {
            format!(
                "   Compiling crate-{i} v0.{}.0 (/work/crates/crate-{i})\n",
                i % 90
            )
        })
        .collect();
    let colored: String = (0..200_000)
        .map(|i| {
            format!(
                "\x1b[0m\x1b[1m\x1b[32m   Compiling\x1b[0m crate-{i} \x1b[38;5;{}mv0.1.0\x1b[0m\n",
                i % 256
            )
        })
        .collect();
    let redraw: String = (0..200_000)
        .map(|i| format!("\r\x1b[K\x1b[1;36mBuilding\x1b[0m [=====>      ] {i}/200000"))
        .collect();
    let endless = ".".repeat(8 << 20);
    for (name, input) in [
        ("plain", &plain),
        ("colored", &colored),
        ("redraw", &redraw),
        ("one endless line", &endless),
    ] {
        for size in [100, 4_096, 65_536] {
            let chunks: Vec<&str> = input
                .as_bytes()
                .chunks(size)
                .map(|chunk| std::str::from_utf8(chunk).unwrap())
                .collect();
            let mut screen = TerminalScreen::default();
            let start = std::time::Instant::now();
            for chunk in &chunks {
                screen.append(chunk);
            }
            let seconds = start.elapsed().as_secs_f64();
            std::hint::black_box(screen.format());
            println!(
                "{name}, {size} byte chunks: {:.0} MB/s",
                input.len() as f64 / 1e6 / seconds
            );
        }
    }
}
