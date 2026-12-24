#![allow(clippy::unwrap_used, reason = "a test ends there")]

use std::fs;
use std::path::PathBuf;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use tempfile::TempDir;

use super::{Page, PageError, read};

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";

struct Folder(TempDir);

impl Folder {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }

    fn path(&self, name: &str) -> String {
        self.0.path().join(name).to_str().unwrap().to_owned()
    }

    fn file(&self, name: &str, bytes: impl AsRef<[u8]>) -> String {
        fs::write(self.path(name), bytes).unwrap();
        self.path(name)
    }
}

fn prepared(html: &str) -> String {
    let page = Page::new(html, true).unwrap();
    assert_eq!(page.missing, Vec::<String>::new());
    page.document()
}

fn png_uri() -> String {
    format!("data:image/png;base64,{}", STANDARD.encode(PNG))
}

#[test]
fn local_images_are_put_into_the_page_and_nothing_else_is_touched() {
    let folder = Folder::new();
    let png = folder.file("shot.png", PNG);
    let svg = folder.file("logo.svg", "<svg/>");
    let ampersand = folder.file("a&b.png", PNG);
    let spaced = folder.file("two words.png", PNG);
    let (png_uri, svg_uri) = (
        png_uri(),
        format!("data:image/svg+xml;base64,{}", STANDARD.encode("<svg/>")),
    );
    let slashes = png.replace('\\', "/");
    let address = format!("file:///{}", slashes.trim_start_matches('/'));
    for (html, expected) in [
        (
            format!("<img src=\"{png}\">"),
            format!("<img src=\"{png_uri}\">"),
        ),
        (
            format!("<img src='{address}'>"),
            format!("<img src='{png_uri}'>"),
        ),
        (
            format!("<img src=\"{}\">", ampersand.replace('&', "&amp;")),
            format!("<img src=\"{png_uri}\">"),
        ),
        (
            format!("<img src=\"{}\">", spaced.replace(' ', "%20")),
            format!("<img src=\"{png_uri}\">"),
        ),
        (
            format!("<img src=\"{svg}#svgView(viewBox(0,0,64,64))\">"),
            format!("<img src=\"{svg_uri}#svgView(viewBox(0,0,64,64))\">"),
        ),
        (
            format!("<div style=\"background:url({slashes})\"></div>"),
            format!("<div style=\"background:url({png_uri})\"></div>"),
        ),
        (
            format!("<style data-base=/assets/>.hero{{background:url( {slashes} )}}</style>"),
            format!("<style data-base=/assets/>.hero{{background:url( {png_uri} )}}</style>"),
        ),
        (
            format!("<script>const all = ['{slashes}', `{svg}`];</script>"),
            format!("<script>const all = ['{png_uri}', `{svg_uri}`];</script>"),
        ),
        (
            format!("<svg><title/></svg><!--><img src=\"{png}\"><!-- note --!><img src=\"{png}\">"),
            format!(
                "<svg><title/></svg><!--><img src=\"{png_uri}\"><!-- note --!><img src=\"{png_uri}\">"
            ),
        ),
    ] {
        let page = prepared(&html);
        assert!(page.contains(&expected), "{html}\n{page}");
    }
    for kept in [
        format!("<p>Saved as \"{png}\"; delete '/missing/old.png' first.</p>"),
        "<div title=\"Saved as '/missing/a.png'\" alt=\"/missing/whole.png\">Done</div>".to_owned(),
        format!("<title>Shots \"{png}\" and '/missing/title.png'</title>"),
        format!("<textarea>Saved as \"{png}\"</textarea>"),
        "<!-- <img src=\"/missing/shot.png\"> -->".to_owned(),
        "<img src=\"https://example.com/a.png\"><img src=\"//cdn.example.com/b.png\"><img src=\"./c.png\">"
            .to_owned(),
        format!("<plaintext>\"{png}\""),
    ] {
        assert!(prepared(&kept).contains(&kept), "{kept}");
        Page::new(&kept, false).unwrap();
    }
    let refused = Page::new(&format!("<img src=\"{png}\">"), false).unwrap_err();
    assert_eq!(refused, PageError::LocalImagesDenied(vec![png]));
}

#[test]
fn what_is_no_image_is_named_and_not_read() {
    let folder = Folder::new();
    let hidden = "API_KEY=abc123";
    fs::create_dir(folder.path("folder.png")).unwrap();
    let paths = [
        folder.path("missing.jpg"),
        folder.path("folder.png"),
        folder.file("secret.png", hidden),
        folder.file("report.svg", format!("<!doctype html><body><svg></svg>{hidden}")),
        folder.file(
            "config.svg",
            format!("<!DOCTYPE config [<!ENTITY a \"a\"><!ENTITY b \"]><svg/>\">]><config>{hidden}</config>"),
        ),
        folder.file("unclosed.svg", "<!DOCTYPE svg [<!ENTITY a \"x><svg/>"),
        folder.file("upper.svg", format!("<SVG/>{hidden}")),
        "/%2Fattacker/share/shot.png".to_owned(),
    ];
    let html: String = paths
        .iter()
        .map(|path| format!("<img src=\"{path}\">"))
        .collect();
    let page = Page::new(&html, true).unwrap();
    assert_eq!(page.missing, paths);
    let drawing = folder.file(
        "fine.svg",
        "<?xml version=\"1.0\"?><!-- > --><!DOCTYPE svg [<!ENTITY a \"]>\">]>\n<svg xmlns='x'/>",
    );
    assert!(prepared(&format!("<img src=\"{drawing}\">")).contains("data:image/svg+xml"));

    let large = folder.path("large.png");
    fs::File::create(&large)
        .unwrap()
        .set_len(10 * 1024 * 1024 + 1)
        .unwrap();
    let error = Page::new(&format!("<img src=\"{large}\">"), true).unwrap_err();
    assert_eq!(
        error.to_string(),
        format!("{large} is 10.1 MiB; each local image must be at most 10.0 MiB.")
    );
}

#[test]
fn heights_that_follow_the_viewport_are_refused() {
    for html in [
        "<style>main{min-height:100vh}</style>",
        "<style media=screen>main{height: calc(100dvh - 2rem)}",
        "<style media=\"(width > 400px)\">main{height:100vh}</style>",
        "<div style='top:.5svh'></div>",
        "<div style=height:100vh></div>",
        "<style>main{min-height:100vmax}</style>",
        "<div style='margin-top:-50vh'></div>",
        "<style-guide style='height:100vh'><p>hi</p></style-guide>",
        "<script>box.innerHTML = \"<div style='height:100vh'></div>\";</script>",
        "<script type=\"text/plain\" style=\"display:block;height:100vh\">example</script>",
        "<div title=it's style=\"height:100vh\">hi</div>",
        "<div data-x=foo=\"bar style=\"height:100vh\">hi</div>",
        "<main style='min-height:1e2vh'></main>",
        "<style>main{min-height:1e+2vh}</style>",
        "<style>p::after{content:\"\\\\\"}main{height:100vh}</style>",
        "<style>/* don't */main{height:/* full */100vh}/* it's */</style>",
        "<style>p{font:14px/3vh sans-serif}</style>",
        "<style>main{background:url(https://example.com/*);height:100vh}</style>",
        "<style>.x\\'y{height:100vh;--label:'ok'}</style>",
        "<main style=\"--a:&quot;'&quot;;height:100vh;--b:&quot;'&quot;\">x</main>",
        "<script>document.write(\"<style>\" + 'main{height:100vh}' + \"</style>\");</script>",
    ] {
        let error = Page::new(html, true).unwrap_err();
        assert!(matches!(error, PageError::ViewportHeight(_)), "{html}");
    }
    let long = format!("<style>{}vx</style>", "1".repeat(200_000));
    for html in [
        "<style>main{width:100vw;height:320px}</style><img src=\"data:image/png;base64,AB1vh+2vh/3vhC\"><div style=\"background:url(&quot;data:image/png;base64,AB1vh+2vh/3vhC&quot;)\"></div>",
        "<style>.h-100vmax,.min-h-100vb,.h\\+100vh,.h\\/100vh{height:200px}</style><main class=\"h-100vmax\">hi</main>",
        "<p>Avoid 100vh here.</p><!-- <div style=\"height:100vh\"></div> --><script>const unit = '100vh';</script>",
        "<style-guide title=\"Example style='height:100vh'\">ok</style-guide>",
        "<script>const markup = '<!-- <div style=\"height:100vh\"></div> -->';</script>",
        "<style>p::after{content:\"\\\"100vh\\\"\"}</style>",
        &long,
    ] {
        assert!(Page::new(html, true).is_ok(), "{html:.200}");
    }
}

#[test]
fn the_look_of_vanish_comes_before_the_page() {
    let theme = "<style>:root{color-scheme:dark;";
    for (html, start) in [
        ("<p>x</p>", "<!doctype html><head><meta name=\"viewport\""),
        (
            "<!DOCTYPE html><p>x</p>",
            "<!DOCTYPE html><head><meta name=\"viewport\"",
        ),
        (
            "<html lang=en><body>x",
            "<html lang=en><head><meta name=\"viewport\"",
        ),
        (
            "<!-- <head> --><html><head><title><head></title>",
            "<!-- <head> --><html><head><meta name=\"viewport\"",
        ),
        (
            "<head><meta name=viewport content=\"width=400\">",
            "<head><style>:root",
        ),
        (
            "<html><template><head></template><head id=a>",
            "<html><template><head></template><head id=a><meta",
        ),
    ] {
        let page = Page::new(html, true).unwrap();
        let document = page.document();
        assert!(document.starts_with(start), "{html}\n{document:.200}");
        assert!(document.contains(theme));
        assert!(document.contains("html{background:var(--background)}"));
        assert!(!page.in_chat().contains("html{background"));
        assert!(document.ends_with(html.rsplit('>').next().unwrap()));
    }
    // An image in front of the place moves it along.
    let folder = Folder::new();
    let png = folder.file("a.png", PNG);
    let html = format!("<html style=\"--a:'{}'\"><head><p>", png.replace('\\', "/"));
    let expected = format!("<html style=\"--a:'{}'\"><head><meta", png_uri());
    assert!(prepared(&html).starts_with(&expected));
}

#[test]
fn a_page_is_read_from_a_whole_document_only() {
    let folder = Folder::new();
    let page = folder.file("page.html", "\u{feff}<!doctype html><p>First draft</p>");
    assert_eq!(read(&page).unwrap(), "<!doctype html><p>First draft</p>");
    fs::create_dir(folder.path("folder.html")).unwrap();
    for file in [
        "page.html".to_owned(),
        "//attacker/share/page.html".to_owned(),
        folder.file("id_rsa", "<!doctype html>PRIVATE KEY"),
        folder.file("renamed.html", "API_KEY=abc123"),
        folder.file("fragment.html", "<p>hi</p>"),
        folder.path("folder.html"),
    ] {
        assert_eq!(read(&file).unwrap_err(), PageError::NotAPage(file));
    }
    let missing = folder.path("missing.html");
    assert_eq!(read(&missing).unwrap_err(), PageError::NotFound(missing));
    let huge: PathBuf = folder.path("huge.html").into();
    let size = 25 * 1024 * 1024 + 1;
    fs::File::create(&huge).unwrap().set_len(size).unwrap();
    let huge = huge.to_str().unwrap();
    assert_eq!(
        read(huge).unwrap_err().to_string(),
        format!("{huge} is 25.1 MiB; a page must be at most 25.0 MiB.")
    );
}
