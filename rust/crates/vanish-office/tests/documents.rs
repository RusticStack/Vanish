//! Small documents with what real ones have.
#![allow(clippy::unwrap_used)]

use std::io::{Cursor, Write as _};

use vanish_office::{Error, Format, text, write_text};
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

fn document(parts: &[(&str, &str)]) -> Cursor<Vec<u8>> {
    let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, content) in parts {
        archive
            .start_file(*name, SimpleFileOptions::default())
            .unwrap();
        archive.write_all(content.as_bytes()).unwrap();
    }
    archive.finish().unwrap()
}

fn links(links: &[(&str, &str, &str)]) -> String {
    let links = links.iter().map(|(id, kind, target)| {
        let mode = if target.starts_with("https:") {
            "TargetMode=\"External\""
        } else {
            ""
        };
        format!("<Relationship Id=\"{id}\" Type=\"http://x/{kind}\" Target=\"{target}\" {mode}/>")
    });
    format!(
        "<Relationships>{}</Relationships>",
        links.collect::<String>()
    )
}

#[test]
fn a_word_document_reads_as_its_author_sees_it() {
    let body = r#"<?xml version="1.0"?><w:document><w:body>
<w:p><w:pPr><w:pStyle w:val="berschrift1"/><w:tabs><w:tab w:val="left"/></w:tabs></w:pPr><w:r><w:t>Plan &amp; cost</w:t></w:r></w:p>
<w:p><w:r><w:t xml:space="preserve">We </w:t></w:r><w:del><w:r><w:delText>never </w:delText><w:t>old</w:t></w:r></w:del><w:ins><w:r><w:t>always</w:t></w:r></w:ins><w:r><w:t xml:space="preserve"> ship</w:t><w:footnoteReference w:id="2"/></w:r><w:r><w:commentReference w:id="0"/></w:r><w:r><w:t xml:space="preserve">, see </w:t></w:r><w:hyperlink r:id="l1"><w:r><w:t>the site</w:t></w:r></w:hyperlink></w:p>
<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="3"/></w:numPr></w:pPr><w:r><w:t>one</w:t></w:r></w:p>
<w:p><w:pPr><w:numPr><w:ilvl w:val="1"/><w:numId w:val="3"/></w:numPr></w:pPr><w:r><w:t>two</w:t></w:r></w:p>
<w:tbl><w:tr><w:tc><w:p><w:r><w:t>Item</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>a|b</w:t></w:r></w:p></w:tc></w:tr>
<w:tr><w:tc><w:p><w:r><w:t>Desk</w:t></w:r></w:p><w:p><w:r><w:t>new</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
</w:body></w:document>"#;
    let file = document(&[
        (
            "_rels/.rels",
            &links(&[("r1", "officeDocument", "/word/document.xml")]),
        ),
        ("word/document.xml", body),
        (
            "word/_rels/document.xml.rels",
            &links(&[
                ("s", "styles", "styles.xml"),
                ("f", "footnotes", "footnotes.xml"),
                ("c", "comments", "comments.xml"),
                ("l1", "hyperlink", "https://example.com/"),
            ]),
        ),
        (
            "word/styles.xml",
            r#"<w:styles><w:style w:styleId="berschrift1"><w:name w:val="heading 1"/></w:style></w:styles>"#,
        ),
        (
            "word/footnotes.xml",
            r#"<w:footnotes><w:footnote w:type="separator" w:id="0"><w:p><w:r><w:t>x</w:t></w:r></w:p></w:footnote><w:footnote w:id="2"><w:p><w:r><w:t xml:space="preserve"> On Fridays.</w:t></w:r></w:p></w:footnote></w:footnotes>"#,
        ),
        (
            "word/comments.xml",
            r#"<w:comments><w:comment w:id="0" w:author="Kim"><w:p><w:r><w:t>Really?</w:t></w:r></w:p></w:comment></w:comments>"#,
        ),
    ]);
    assert_eq!(
        text(file, Format::Word).unwrap(),
        "# Plan & cost\n\n\
         We always ship[^2][comment 0], see [the site](https://example.com/)\n\n\
         - one\n  - two\n\n\
         | Item | a\\|b |\n| --- | --- |\n| Desk<br><br>new |  |\n\n\
         [^2]: On Fridays.\n\n\
         [comment 0] Kim: Really?"
    );
}

#[test]
fn a_workbook_shows_names_of_cells_and_dates() {
    let sheet = r#"<worksheet><sheetData>
<row r="1"><c r="A1" t="s"><v>0</v></c><c r="C1" t="inlineStr"><is><t>Due</t></is></c></row>
<row r="4"><c r="A4"><v>12.5</v></c><c r="B4" t="b"><v>1</v></c><c r="C4" s="1"><v>45352</v></c><c r="D4"><f>A4*2</f></c></row>
</sheetData></worksheet>"#;
    let file = document(&[
        (
            "_rels/.rels",
            &links(&[("r1", "officeDocument", "xl/workbook.xml")]),
        ),
        (
            "xl/workbook.xml",
            r#"<workbook><sheets><sheet name="Costs" sheetId="7" r:id="a"/><sheet name="Old" sheetId="8" state="hidden" r:id="b"/></sheets></workbook>"#,
        ),
        (
            "xl/_rels/workbook.xml.rels",
            &links(&[
                ("a", "worksheet", "worksheets/sheet1.xml"),
                ("b", "worksheet", "worksheets/sheet2.xml"),
                ("s", "sharedStrings", "sharedStrings.xml"),
                ("t", "styles", "styles.xml"),
            ]),
        ),
        (
            "xl/sharedStrings.xml",
            "<sst><si><r><t>Am</t></r><r><t>ount</t></r><rPh><t>no</t></rPh></si></sst>",
        ),
        (
            "xl/styles.xml",
            r#"<styleSheet><cellStyleXfs><xf numFmtId="0"/></cellStyleXfs><cellXfs><xf numFmtId="0"/><xf numFmtId="14"/></cellXfs></styleSheet>"#,
        ),
        ("xl/worksheets/sheet1.xml", sheet),
        (
            "xl/worksheets/sheet2.xml",
            "<worksheet><sheetData/></worksheet>",
        ),
    ]);
    assert_eq!(
        text(file, Format::Excel).unwrap(),
        "## Sheet: Costs\n\n\
         |  | A | B | C |\n| --- | --- | --- | --- |\n\
         | 1 | Amount |  | Due |\n| 4 | 12.5 | TRUE | 2024-03-01 |\n\n\
         ## Sheet: Old (hidden)\n\n(empty)\n\n\
         [Some formulas have no saved result and appear as empty cells.]"
    );
}

#[test]
fn slides_come_in_their_order_with_notes() {
    let slide = |title: &str, body: &str| {
        format!(
            r#"<p:sld><p:sp><p:nvPr><p:ph type="title"/></p:nvPr><p:txBody><a:p><a:r><a:t>{title}</a:t></a:r></a:p></p:txBody></p:sp>
<p:sp><p:txBody>{body}</p:txBody></p:sp><p:sp><p:nvPr><p:ph type="sldNum"/></p:nvPr><p:txBody><a:p><a:t>9</a:t></a:p></p:txBody></p:sp></p:sld>"#
        )
    };
    let file = document(&[
        (
            "_rels/.rels",
            &links(&[("r1", "officeDocument", "ppt/presentation.xml")]),
        ),
        (
            "ppt/presentation.xml",
            r#"<p:presentation><p:sldIdLst><p:sldId id="256" r:id="two"/><p:sldId id="257" r:id="one"/></p:sldIdLst></p:presentation>"#,
        ),
        (
            "ppt/_rels/presentation.xml.rels",
            &links(&[
                ("one", "slide", "slides/slide1.xml"),
                ("two", "slide", "slides/slide2.xml"),
            ]),
        ),
        (
            "ppt/slides/slide1.xml",
            &slide("End", "<a:p><a:t>Bye</a:t></a:p>"),
        ),
        (
            "ppt/slides/slide2.xml",
            &slide(
                "Start",
                r#"<a:p><a:t>Hello</a:t></a:p><a:p><a:pPr lvl="1"/><a:t>all</a:t></a:p>"#,
            ),
        ),
        (
            "ppt/slides/_rels/slide2.xml.rels",
            &links(&[("n", "notesSlide", "../notesSlides/notesSlide1.xml")]),
        ),
        (
            "ppt/notesSlides/notesSlide1.xml",
            r#"<p:notes><p:sp><p:ph type="body"/><p:txBody><a:p><a:t>Smile.</a:t></a:p></p:txBody></p:sp></p:notes>"#,
        ),
    ]);
    assert_eq!(
        text(file, Format::PowerPoint).unwrap(),
        "## Slide 1: Start\n\nHello\n- all\n\nNotes: Smile.\n\n## Slide 2: End\n\nBye"
    );
}

#[test]
fn what_is_no_document_leaves_no_text_behind() {
    let folder = tempfile::tempdir().unwrap();
    let (file, target) = (folder.path().join("a.docx"), folder.path().join("a.txt"));
    std::fs::write(&file, "secret, with a password").unwrap();
    assert!(matches!(
        write_text(&file, Format::Word, &target),
        Err(Error::Archive(_))
    ));
    let empty = document(&[
        (
            "_rels/.rels",
            &links(&[("r1", "officeDocument", "word/document.xml")]),
        ),
        ("word/document.xml", "<w:document/>"),
    ]);
    std::fs::write(&file, empty.into_inner()).unwrap();
    assert!(matches!(
        write_text(&file, Format::Word, &target),
        Err(Error::Empty)
    ));
    assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 1);
}

/// Files made to use up the memory of whoever reads them.
#[test]
fn a_small_file_does_not_become_a_huge_text() {
    let main = links(&[("r1", "officeDocument", "main.xml")]);
    let limit = 1024 * 1024 + 100;
    let wide = format!(
        "<d><tbl><tr>{}</tr>{}</tbl></d>",
        "<tc><p><t>x</t></p></tc>".repeat(50_000),
        "<tr><tc/></tr>".repeat(50_000)
    );
    let nested = format!(
        "<d>{}<p><t>x</t></p>{}</d>",
        "<tbl><tr><tc>".repeat(100_000),
        "</tc></tr></tbl>".repeat(100_000)
    );
    let address = format!("https:{}", "a".repeat(1_000_000));
    let linked = format!(
        "<d><p>{}</p></d>",
        "<hyperlink r:id=\"l\"><r><t>x</t></r></hyperlink>".repeat(50_000)
    );
    for body in [wide, nested, linked] {
        let file = document(&[
            ("_rels/.rels", &main),
            ("main.xml", &body),
            (
                "_rels/main.xml.rels",
                &links(&[("l", "hyperlink", &address)]),
            ),
        ]);
        assert!(text(file, Format::Word).map_or(0, |text| text.len()) < limit);
    }

    let file = document(&[
        ("_rels/.rels", &main),
        (
            "main.xml",
            r#"<workbook><sheet name="A" r:id="a"/></workbook>"#,
        ),
        (
            "_rels/main.xml.rels",
            &links(&[("a", "worksheet", "a.xml"), ("s", "sharedStrings", "s.xml")]),
        ),
        (
            "s.xml",
            &format!("<sst><si><t>{}</t></si></sst>", "a".repeat(5_000_000)),
        ),
        (
            "a.xml",
            &format!(
                "<sheet><row>{}</row></sheet>",
                "<c t=\"s\"><v>0</v></c>".repeat(100_000)
            ),
        ),
    ]);
    assert!(text(file, Format::Excel).unwrap().len() < limit);

    let slides = "<sldId r:id=\"s\"/>".repeat(100_000);
    let file = document(&[
        ("_rels/.rels", &main),
        ("main.xml", &format!("<p>{slides}</p>")),
        ("_rels/main.xml.rels", &links(&[("s", "slide", "s.xml")])),
        (
            "s.xml",
            &format!("<sld><x>{}</x></sld>", "a".repeat(4_000_000)),
        ),
    ]);
    assert!(matches!(
        text(file, Format::PowerPoint),
        Err(Error::TooLarge)
    ));
}

#[test]
fn a_word_document_keeps_what_its_styles_spans_and_notes_say() {
    let run = |text: &str| format!("<w:r><w:t>{text}</w:t></w:r>");
    let cell = |text: &str| format!("<w:p>{}</w:p>", run(text));
    let body = format!(
        r#"<w:document><w:body>
<w:p><w:pPr><w:pStyle w:val="Aufz"/></w:pPr>{}</w:p>
<w:p><w:pPr><w:pStyle w:val="Sub"/></w:pPr>{}</w:p>
<w:p><w:r><w:rPr><w:strike/></w:rPr><w:t>old</w:t></w:r><w:r><w:ruby><w:rt>{}</w:rt><w:rubyBase>{}</w:rubyBase></w:ruby></w:r><w:r><w:drawing><wp:docPr descr="A red fox"/></w:drawing></w:r></w:p>
<w:tbl><w:tr><w:tc>{}</w:tc><w:tc>{}</w:tc><w:tc>{}</w:tc></w:tr>
<w:tr><w:tc><w:tcPr><w:gridSpan w:val="2"/></w:tcPr>{}</w:tc><w:tc>{}</w:tc></w:tr></w:tbl>
</w:body></w:document>"#,
        run("item"),
        run("Costs"),
        run("spoken"),
        run("written"),
        cell("Item"),
        cell("Count"),
        cell("Price"),
        cell("Total"),
        cell("90"),
    );
    let file = document(&[
        (
            "_rels/.rels",
            &links(&[("r1", "officeDocument", "word/document.xml")]),
        ),
        ("word/document.xml", &body),
        (
            "word/_rels/document.xml.rels",
            &links(&[
                ("rId1", "hyperlink", "https://wrong.example/"),
                ("rId2", "footnotes", "footnotes.xml"),
                ("rId3", "styles", "styles.xml"),
            ]),
        ),
        (
            "word/styles.xml",
            r#"<w:styles><w:style w:styleId="H2"><w:name w:val="heading 2"/></w:style>
<w:style w:styleId="Sub"><w:name w:val="Sub"/><w:basedOn w:val="H2"/></w:style>
<w:style w:styleId="Aufz"><w:name w:val="List Bullet"/><w:pPr><w:numPr><w:numId w:val="1"/></w:numPr></w:pPr></w:style></w:styles>"#,
        ),
        (
            "word/footnotes.xml",
            &format!(
                r#"<w:footnotes><w:footnote w:id="1"><w:p><w:hyperlink rel:id="rId1">{}</w:hyperlink></w:p></w:footnote></w:footnotes>"#,
                run("source")
            ),
        ),
        (
            "word/_rels/footnotes.xml.rels",
            &links(&[("rId1", "hyperlink", "https://right.example/")]),
        ),
    ]);
    assert_eq!(
        text(file, Format::Word).unwrap(),
        "- item\n\n## Costs\n\n~~old~~written![A red fox]()\n\n\
         | Item | Count | Price |\n| --- | --- | --- |\n| Total |  | 90 |\n\n\
         [^1]: [source](https://right.example/)"
    );
}

/// A workbook of two sheets, the second with a 7 in it.
fn workbook(first: &str) -> Cursor<Vec<u8>> {
    document(&[
        (
            "_rels/.rels",
            &links(&[("r1", "officeDocument", "main.xml")]),
        ),
        (
            "main.xml",
            r#"<workbook><sheet name="One" r:id="a"/><sheet name="Two" r:id="b"/></workbook>"#,
        ),
        (
            "_rels/main.xml.rels",
            &links(&[
                ("a", "worksheet", "a.xml"),
                ("b", "worksheet", "b.xml"),
                ("t", "styles", "styles.xml"),
            ]),
        ),
        (
            "styles.xml",
            r#"<styleSheet><cellXfs><xf numFmtId="0"/><xf numFmtId="46"/><xf numFmtId="10"/></cellXfs></styleSheet>"#,
        ),
        ("a.xml", first),
        ("b.xml", "<worksheet><row><c><v>7</v></c></row></worksheet>"),
    ])
}

#[test]
fn a_workbook_marks_what_is_hidden_and_shows_hours_and_percent() {
    let file = workbook(
        r#"<worksheet><cols><col min="2" max="2" hidden="1"/></cols>
<row r="1"><c r="C1" s="2"><v>0.256</v></c><c r="A1" s="1"><v>1.5</v></c><c r="B1"><v>3</v></c></row>
<row r="2" hidden="1"><c r="A2"><v>4</v></c></row></worksheet>"#,
    );
    assert_eq!(
        text(file, Format::Excel).unwrap(),
        "## Sheet: One\n\n\
         |  | A | B (hidden) | C |\n| --- | --- | --- | --- |\n\
         | 1 | 36:00 | 3 | 25.6% |\n| 2 (hidden) | 4 |  |  |\n\n\
         ## Sheet: Two\n\n|  | A |\n| --- | --- |\n| 1 | 7 |"
    );
}

#[test]
fn a_long_sheet_is_cut_and_the_next_one_still_shown() {
    for (rows, is_cut) in [(10_000, false), (10_001, true)] {
        let rows = "<row><c><v>1</v></c></row>".repeat(rows);
        let text = text(
            workbook(&format!("<worksheet>{rows}</worksheet>")),
            Format::Excel,
        )
        .unwrap();
        assert!(text.contains("| 10000 | 1 |\n\n## Sheet: Two\n\n|  | A |"));
        assert_eq!(text.ends_with("[Extracted text truncated.]"), is_cut);
    }
}

#[test]
fn a_document_that_nests_without_end_is_refused() {
    let file = document(&[
        (
            "_rels/.rels",
            &links(&[("r1", "officeDocument", "main.xml")]),
        ),
        ("main.xml", &"<w:p>".repeat(1_000)),
    ]);
    assert!(matches!(text(file, Format::Word), Err(Error::TooDeep)));
}
