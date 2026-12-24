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
