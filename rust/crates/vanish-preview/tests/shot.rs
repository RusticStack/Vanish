//! Pictures of pages that agents write, by the real browser. See the README for how to run it.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use support::{Site, preview_with};
use vanish_preview::{PageMessage, PageShot, PictureError};

fn shot(html: &str) -> PageShot {
    PageShot {
        html: html.to_owned(),
        width: 360,
        scale: 2.0,
        max_height: 4_000,
        transparent: false,
        fragment: String::new(),
        limit: Duration::from_secs(60),
        install: false,
    }
}

/// Width, height and whether it has an alpha channel, from a PNG's first bytes.
fn shape(png: &[u8]) -> (u32, u32, bool) {
    assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
    let number = |at: usize| u32::from_be_bytes(png[at..at + 4].try_into().unwrap());
    (number(16), number(20), png[25] == 6)
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the pinned browser"]
async fn a_page_is_drawn_and_told() {
    let running = preview_with(None, None);
    let page = r##"<!doctype html><title>Report</title>
        <style>
          html, body { margin: 0 }
          #box { height: 100px; background: teal; width: 50% }
          @media (prefers-color-scheme: dark) { #box { height: 300px } }
        </style>
        <div id=box></div>
        <script>
          console.log("%s of %d", "one", 2);
          console.warn(location.hash, typeof RTCPeerConnection, isSecureContext);
          throw new Error("on purpose");
        </script>"##;
    let mut asked = shot(page);
    asked.fragment = "#theme".to_owned();
    asked.transparent = true;
    let picture = running.preview.picture(&asked).await.unwrap();
    assert_eq!(
        (picture.content_height, picture.captured_height),
        (300, 300)
    );
    assert_eq!(shape(&picture.png), (720, 600, true));
    let said: Vec<(&str, &str)> = picture
        .console
        .iter()
        .map(|message| (message.level, message.text.as_str()))
        .collect();
    assert_eq!(said[0], ("log", "one of 2"));
    assert_eq!(said[1], ("warning", "#theme undefined true"));
    assert_eq!(said[2].0, "error");
    assert!(
        said[2]
            .1
            .starts_with("Error: on purpose\n    at page.html:"),
        "{said:?}"
    );
    assert_eq!(said.len(), 3);

    let mut long = shot("<style>body{margin:0;height:9000px}</style>");
    long.scale = 1.0;
    long.max_height = 1_500;
    let picture = running.preview.picture(&long).await.unwrap();
    assert_eq!(
        (picture.content_height, picture.captured_height),
        (9000, 1500)
    );
    assert_eq!(shape(&picture.png), (360, 1500, false));
    running.preview.close().await;
    let after = running.preview.picture(&long).await;
    assert!(matches!(after, Err(PictureError::Browser(_))), "{after:?}");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the pinned browser"]
async fn a_page_reaches_nothing_of_this_computer() {
    let site = Site::pages(&[
        ("/", "secret"),
        ("/frame", "<script>parent.postMessage('in','*')</script>"),
    ])
    .await;
    let running = preview_with(None, None);
    let page = format!(
        r#"<body>
        <img src="{here}img"><iframe src="{here}frame"></iframe><link rel=prefetch href="{here}prefetch">
        <link rel=stylesheet href="{name}style"><script src="http://127.1:{port}/script"></script>
        <script>
          const tries = [fetch("{here}fetch"), fetch("{name}fetch"), fetch("file:///etc/passwd"),
            fetch("http://vanish-page.localhost/other"),
            new Promise((yes, no) => {{ const socket = new WebSocket("ws://127.0.0.1:{port}/socket"); socket.onopen = yes; socket.onerror = no; }})];
          navigator.sendBeacon("{here}beacon", "x");
          const opened = window.open("{here}window");
          const done = Promise.allSettled(tries).then((all) => console.info(all.map((one) => one.status).join(), !!opened));
          document.fonts.add(new FontFace("Late", "url({here}font)"));
          setTimeout(() => location.href = "{here}away", 0);
        </script>"#,
        here = site.url("/"),
        name = site.other("/"),
        port = site.port,
    );
    let picture = running.preview.picture(&shot(&page)).await.unwrap();
    // Loading waits for the frame and the picture, not for the requests of scripts.
    let told = picture
        .console
        .iter()
        .find(|message| message.level == "info");
    if let Some(told) = told {
        assert_eq!(
            told.text,
            "rejected,rejected,rejected,rejected,rejected false"
        );
    }
    assert_eq!(*site.asked.lock().unwrap(), Vec::<String>::new());
    running.preview.close().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the pinned browser"]
async fn a_page_stays_and_is_given_once() {
    let site = Site::pages(&[("/", "secret")]).await;
    let running = preview_with(None, None);
    let page = r#"<!doctype html><style>html, body { margin: 0 } iframe { display: block; height: 100px; border: 0 }</style>
        <script>
          addEventListener("message", ({ data }) => console.info(data));
          const asked = Array.from({ length: 5 }, () => fetch("page.html"));
          Promise.allSettled(asked).then((all) => console.info("given again: " + all.filter((one) => one.status === "fulfilled").length));
        </script>
        <iframe src="page.html"></iframe>
        <iframe sandbox="allow-scripts" srcdoc="<script>parent.postMessage('sandboxed: ' + typeof RTCPeerConnection, '*')</script>"></iframe>
        <iframe src="data:text/html,<script>parent.postMessage('data: ' + typeof RTCPeerConnection, '*')</script>"></iframe>"#;
    let mut heard = BTreeSet::new();
    // A picture does not wait for what frames and scripts say after they were loaded. Few requests:
    // each refused one is a message too, and only the first 20 are kept.
    for _ in 0..20 {
        let picture = running.preview.picture(&shot(page)).await.unwrap();
        assert_eq!(picture.content_height, 300);
        let said = picture.console.into_iter();
        heard.extend(said.filter(|it| it.level == "info").map(|it| it.text));
        if heard.len() == 3 {
            break;
        }
    }
    let good = ["data: undefined", "given again: 0", "sandboxed: undefined"];
    assert!(heard.iter().eq(good), "{heard:?}");

    let away = site.url("/");
    let leaving = format!(
        r#"{page}<script>setTimeout(() => location.reload(), 0); setTimeout(() => location.href = "{away}", 0);</script>"#
    );
    let picture = running.preview.picture(&shot(&leaving)).await.unwrap();
    assert_eq!(picture.content_height, 300);
    let stays = |it: &PageMessage| it.level == "warning" && it.text.ends_with(&away);
    assert!(picture.console.iter().any(stays), "{:?}", picture.console);
    assert_eq!(*site.asked.lock().unwrap(), Vec::<String>::new());
    running.preview.close().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the pinned browser"]
async fn a_page_that_never_ends_holds_no_other() {
    let running = preview_with(Some(Duration::from_secs(1)), None);
    let none = running.preview.processes();
    assert!(none.is_empty());
    // The first start of the browser is not what is measured.
    running.preview.picture(&shot("hello")).await.unwrap();
    let mut endless = shot("<script>for (;;) {}</script>");
    endless.limit = Duration::from_secs(3);
    let began = Instant::now();
    let good = shot("<p>hello");
    let (late, other, third) = tokio::join!(
        running.preview.picture(&endless),
        running.preview.picture(&good),
        running.preview.picture(&good),
    );
    assert_eq!(
        late.unwrap_err(),
        PictureError::Late(Duration::from_secs(3))
    );
    assert!(other.is_ok() && third.is_ok(), "{other:?} {third:?}");
    assert!(began.elapsed() < Duration::from_secs(20));
    assert_eq!(running.preview.processes().len(), 1);
    // The process ends when no other picture follows.
    let end = Instant::now() + Duration::from_secs(20);
    while !running.preview.processes().is_empty() {
        assert!(Instant::now() < end, "the browser stays");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    running.preview.close().await;
}

#[tokio::test]
async fn without_a_browser_nothing_is_installed() {
    let folder = tempfile::tempdir().unwrap();
    let preview = vanish_preview::Preview::new(vanish_preview::PreviewOptions {
        browsers: vanish_preview::browsers::BrowsersOptions {
            folder: folder.path().join("server-browser"),
            install: vanish_preview::install::Install::new(folder.path()),
            setup_command: String::new(),
            launcher: None,
            scripts: Vec::new(),
            idle: None,
        },
        attachments: folder.path().join("attachments"),
        screenshots: folder.path().join("screenshots"),
        unwatched: None,
        runtime: tokio::runtime::Handle::current(),
    });
    let refused = preview.picture(&shot("hello")).await;
    assert_eq!(refused.unwrap_err(), PictureError::NotInstalled);
}
