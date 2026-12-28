use super::{Draft, Kind};

fn draft(text: &str) -> Draft {
    let mut draft = Draft::default();
    assert!(draft.edit(1, 0..0, text));
    draft
}

#[test]
fn the_budget_keeps_complete_groups_on_one_or_many_lines() {
    for pair in ["`x` ", "`x`\n", "**x** ", "~~x~~ ", "_x_ "] {
        let spans = draft(&pair.repeat(5_000)).markdown(0, 5_000);
        assert_eq!(spans.len(), 498);
        for group in spans.as_chunks::<3>().0 {
            assert_eq!(group[0].kind, Kind::Mark);
            assert_ne!(group[1].kind, Kind::Mark);
            assert_eq!(group[2].kind, Kind::Mark);
            assert_eq!(group[0].end, group[1].start);
            assert_eq!(group[1].end, group[2].start);
        }
    }
    let dense = "`x` ".repeat(166);
    assert_eq!(
        draft(&format!("# title\n{dense}")).markdown(0, 1).len(),
        500
    );
    for last in ["# title", "> quote"] {
        assert_eq!(
            draft(&format!("- item\n{dense}\n{last}"))
                .markdown(0, 2)
                .len(),
            499
        );
    }
    let shown = draft(&format!("{dense}\n**visible**")).markdown(1, 1);
    assert!(
        shown
            .iter()
            .any(|span| span.line == 1 && span.kind == Kind::Strong)
    );
}

#[test]
fn offsets_and_precedence_match_the_short_text_editor() {
    use Kind::*;
    let text = "🧭 **太陽** `*x*` _𝛃_ ~~no~~\n- [x] [A\\]𝛃](./x) $build model:x/abc\n> # note\n~~~ts\n**ignored**\n~~~~\n# Good";
    let index = draft(text);
    let spans: Vec<_> = index
        .markdown(0, 6)
        .iter()
        .map(|s| (s.line, s.start, s.end, s.kind))
        .collect();
    assert_eq!(
        spans,
        [
            (0, 10, 11, Mark),
            (0, 11, 14, Code),
            (0, 14, 15, Mark),
            (0, 3, 5, Mark),
            (0, 5, 7, Strong),
            (0, 7, 9, Mark),
            (0, 21, 23, Mark),
            (0, 23, 25, Strike),
            (0, 25, 27, Mark),
            (0, 16, 17, Mark),
            (0, 17, 19, Emphasis),
            (0, 19, 20, Mark),
            (1, 0, 6, Mark),
            (2, 2, 8, Quote),
            (2, 0, 2, Mark),
            (3, 0, 5, Mark),
            (4, 0, 11, Block),
            (5, 0, 4, Mark),
            (6, 0, 2, Mark),
            (6, 2, 6, Heading)
        ]
    );
    let chips: Vec<_> = index
        .chips()
        .iter()
        .map(|c| (c.line, c.start, c.end, c.offset, c.label_length))
        .collect();
    assert_eq!(
        chips,
        [(1, 6, 18, 34, 5), (1, 19, 25, 47, 0), (1, 26, 37, 54, 0)]
    );
    assert_eq!(index.word_start(1, 36), 26);
    assert_eq!(index.line_start(1), 28);
}

#[test]
fn editing_above_the_viewport_moves_chips_and_changes_the_fence() {
    let body = format!(
        "{}**inside**\n~~~~\n  $ship [a\\]𐀀](./a) model:x/job\n",
        "a\n".repeat(90)
    );
    let mut index = draft(&format!("🧭\n~~~rs\n{body}"));
    assert_eq!(index.chips()[1].offset, 213);
    assert!(
        index
            .markdown(92, 92)
            .iter()
            .any(|s| s.line == 92 && s.kind == Kind::Block)
    );

    assert!(index.edit(2, 3..6, "paste\nnote"));
    let pasted = draft(&format!("🧭\npaste\nnoters\n{body}"));
    assert_eq!(index.chips(), pasted.chips());
    assert_eq!(index.markdown(93, 93), pasted.markdown(93, 93));
    assert!(
        index
            .markdown(93, 93)
            .iter()
            .any(|s| s.line == 93 && s.kind == Kind::Strong)
    );
    assert!(index.edit(3, 3..13, "~~~"));
    assert_eq!(index.chips()[1].offset, 213);
    assert_eq!(index.chips()[1].line, 94);
    assert!(
        index
            .markdown(92, 92)
            .iter()
            .any(|s| s.line == 92 && s.kind == Kind::Block)
    );
}

#[test]
fn invalid_ranges_and_old_revisions_leave_the_next_edit_usable() {
    let mut index = draft("😃 [x](a)");
    assert!(!index.edit(1, 0..0, "stale"));
    assert!(!index.edit(3, 0..0, "skipped"));
    assert!(!index.edit(2, 10..11, "outside"));
    assert_eq!(index.chips()[0].start, 3);
    // Deleting just one unit still leaves a column before the space.
    assert!(index.edit(2, 1..2, ""));
    assert_eq!(index.chips()[0].start, 2);
    assert!(index.edit(3, 0..1, "🧭\n"));
    assert_eq!(index.chips()[0].offset, 4);
    assert_eq!(index.chips()[0].line, 1);
}

#[test]
fn a_deleted_chip_makes_room_for_the_next_within_the_limit() {
    let mut index = draft(&format!("{}[last](./last)", "$skill ".repeat(500)));
    assert_eq!(index.chips().len(), 500);
    assert_eq!(index.chips()[499].label_length, 0);
    assert!(index.edit(2, 0..7, ""));
    assert_eq!(index.chips()[499].label_length, 4);
}
