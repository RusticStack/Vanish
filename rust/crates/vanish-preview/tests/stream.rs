//! A tab's pictures and the user's input, over the same stream as the app.
//!
//! `VANISH_TEST_BROWSER=<chrome-headless-shell> cargo test -p vanish-preview --test stream -- --ignored`
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use std::time::Duration;

use serde_json::{Value, json};
use support::{Reply, Site, Viewer, preview, preview_with};
use vanish_preview_wire::stream::{
    Controller, DialogAnswer, FromServer, FromViewer, KeyAction, MouseAction, MouseButton, NoteTool,
};

const PAGE: &str = "<!doctype html><title>Yard</title><style>body{margin:0;font:16px Arial}</style>
<button style='position:absolute;left:0;top:0;width:200px;height:100px' onclick='this.textContent = \"Pressed\"'>Press</button>
<input style='position:absolute;left:0;top:120px;width:200px;height:40px'>
<div id=box style='position:absolute;left:300px;top:0;width:200px;height:200px;overflow:auto'><div style='height:2000px'>Tall</div></div>
<div id=mark style='position:absolute;left:600px;top:0;width:100px;height:100px;background:#fff'></div>";

async fn yard() -> Site {
    Site::pages(&[
        ("/", PAGE),
        ("/next", "<title>Next</title><p>Next page</p>"),
        (
            "/lively",
            "<title>Lively</title><canvas id=c width=1280 height=800></canvas><script>const c = document.querySelector('#c').getContext('2d'); let n = 0; (function draw() { c.fillStyle = `hsl(${n++ % 360} 80% 50%)`; c.fillRect(0, 0, 1280, 800); requestAnimationFrame(draw); })();</script>",
        ),
        (
            "/asks",
            "<title>Asks</title><button style='position:absolute;left:0;top:0;width:200px;height:100px' onclick='document.title = String(prompt(\"Name?\", \"Aurora\"))'>Ask</button>",
        ),
        (
            "/files",
            "<title>Files</title><style>*{position:absolute;left:0;width:200px;height:50px}</style><input type=file accept='.csv' style='top:0' onchange='this.files[0].text().then(text => document.title = this.files[0].name + \":\" + text)'><a href='/orders.csv' download style='top:100px'>Save</a><a href='/next' target=_blank style='top:200px'>Window</a><select style='top:300px'><option>One<option>Two</select>",
        ),
        ("/orders.csv", "a,b"),
    ])
    .await
}

fn mouse(action: MouseAction, x: f64, y: f64) -> FromViewer {
    FromViewer::Mouse {
        action,
        x,
        y,
        button: MouseButton::Left,
        buttons: u8::from(action == MouseAction::Down),
        click_count: Some(1),
        modifiers: 0,
    }
}

async fn click(viewer: &mut Viewer, x: f64, y: f64) {
    viewer.say(&mouse(MouseAction::Down, x, y)).await;
    viewer.say(&mouse(MouseAction::Up, x, y)).await;
}

/// Opens a page as the user does, and takes control once it is there and drawn: what is done before
/// that is done in the empty page.
async fn opened(running: &support::Running, address: &str, title: &str) -> (String, Viewer) {
    let tab = running.open(address).tab_id;
    let mut viewer = Viewer::new(&running.preview, &tab).await;
    becomes(running, &tab, title).await;
    viewer.follow(Duration::from_millis(300)).await;
    viewer.say(&FromViewer::TakeControl).await;
    controls(&mut viewer).await;
    (tab, viewer)
}

async fn controls(viewer: &mut Viewer) {
    viewer
        .until(|said| {
            matches!(
                said,
                FromServer::Control {
                    can_operate: true,
                    ..
                }
            )
            .then_some(())
        })
        .await;
}

/// Asks a tab of the user until it answers so: reading needs no control.
async fn becomes(running: &support::Running, tab: &str, wanted: &str) {
    let mut last = Value::Null;
    for _ in 0..100 {
        let answer = running
            .call("session-1", "preview_status", json!({ "tabId": tab }))
            .await
            .unwrap();
        if answer["title"] == wanted {
            return;
        }
        last = answer;
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("not {wanted}: {last}");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs VANISH_TEST_BROWSER"]
async fn a_still_page_sends_nothing_and_a_change_is_sent_at_once() {
    let site = yard().await;
    let running = preview();
    let opened = running
        .call("session-1", "preview_open", json!({ "url": site.url("/") }))
        .await
        .unwrap();
    let mut viewer = Viewer::new(&running.preview, opened["tabId"].as_str().unwrap()).await;
    let first = viewer.picture().await;
    assert!(first.starts_with(&[0xff, 0xd8, 0xff]), "not a JPEG");
    viewer.follow(Duration::from_secs(1)).await;
    assert_eq!(
        viewer.follow(Duration::from_secs(2)).await,
        0,
        "a still page was sent"
    );

    let paint = "document.querySelector('#mark').style.background = 'red'; 1";
    running.value("session-1", paint).await;
    assert_ne!(viewer.picture().await, first);
    viewer.follow(Duration::from_millis(500)).await;

    viewer.say(&FromViewer::Pause).await;
    viewer.follow(Duration::from_millis(300)).await;
    running
        .value(
            "session-1",
            "document.querySelector('#mark').style.background = 'blue'; 1",
        )
        .await;
    assert_eq!(
        viewer.follow(Duration::from_secs(1)).await,
        0,
        "sent while nobody looks"
    );
    viewer.say(&FromViewer::Resume).await;
    viewer.picture().await;
    running.preview.close().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs VANISH_TEST_BROWSER"]
async fn a_viewer_that_draws_slowly_gets_few_pictures() {
    let site = yard().await;
    let running = preview();
    let opened = running
        .call(
            "session-1",
            "preview_open",
            json!({ "url": site.url("/lively") }),
        )
        .await
        .unwrap();
    let mut viewer = Viewer::new(&running.preview, opened["tabId"].as_str().unwrap()).await;
    viewer.picture().await;
    let quick = viewer.follow(Duration::from_secs(2)).await;
    assert!(quick >= 30, "only {quick} pictures in two seconds");
    viewer.slow = true;
    let waiting = viewer.follow(Duration::from_secs(2)).await;
    assert!(waiting <= 6, "{waiting} pictures without an answer");
    viewer.slow = false;
    for _ in 0..waiting {
        viewer.say(&FromViewer::Ack).await;
    }
    assert!(viewer.follow(Duration::from_secs(1)).await > 6);
    running.preview.close().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs VANISH_TEST_BROWSER"]
async fn the_user_clicks_types_scrolls_and_navigates() {
    let site = yard().await;
    let running = preview();
    let (tab, mut viewer) = opened(&running, &site.url("/"), "Yard").await;
    click(&mut viewer, 50.0, 50.0).await;
    click(&mut viewer, 50.0, 140.0).await;
    viewer
        .say(&FromViewer::Text {
            text: "Hafen ä".to_owned(),
        })
        .await;
    for action in [KeyAction::Down, KeyAction::Up] {
        viewer
            .say(&FromViewer::Key {
                action,
                key: "Backspace".to_owned(),
                code: "Backspace".to_owned(),
                text: None,
                modifiers: 0,
                key_code: Some(8),
            })
            .await;
    }
    viewer
        .say(&FromViewer::Wheel {
            x: 400.0,
            y: 100.0,
            delta_x: 0.0,
            delta_y: 240.0,
            modifiers: 0,
        })
        .await;
    viewer.follow(Duration::from_millis(500)).await;

    // The agent waits while the user has the page, and goes on afterwards.
    let refused = running
        .call(
            "session-1",
            "preview_act",
            json!({ "action": "click", "x": 5, "y": 5, "tabId": tab, "timeoutMs": 500 }),
        )
        .await
        .unwrap_err();
    assert!(refused.to_lowercase().contains("control"), "{refused}");
    viewer.say(&FromViewer::ReleaseControl).await;
    viewer
        .until(|said| {
            matches!(
                said,
                FromServer::Control {
                    controller: Controller::Unclaimed,
                    ..
                }
            )
            .then_some(())
        })
        .await;
    let read = "[document.querySelector('button').textContent, document.querySelector('input').value, document.querySelector('#box').scrollTop > 0]";
    let state = running
        .call(
            "session-1",
            "preview_evaluate",
            json!({ "tabId": tab, "expression": read }),
        )
        .await
        .unwrap();
    assert_eq!(state["value"], json!(["Pressed", "Hafen ", true]));

    viewer.say(&FromViewer::TakeControl).await;
    viewer
        .say(&FromViewer::Navigate {
            url: site.url("/next"),
        })
        .await;
    becomes(&running, &tab, "Next").await;
    viewer.say(&FromViewer::History { delta: -1 }).await;
    becomes(&running, &tab, "Yard").await;
    viewer
        .say(&FromViewer::Resize {
            width: 700.0,
            height: 500.0,
        })
        .await;
    viewer
        .until(|said| {
            matches!(
                said,
                FromServer::Viewport {
                    width: 700,
                    height: 500
                }
            )
            .then_some(())
        })
        .await;
    running.preview.close().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs VANISH_TEST_BROWSER"]
async fn questions_files_windows_and_lists_reach_the_user() {
    let site = yard().await;
    let running = preview();
    let (tab, mut viewer) = opened(&running, &site.url("/asks"), "Asks").await;
    click(&mut viewer, 50.0, 50.0).await;
    let dialog = viewer
        .until(|said| match said {
            FromServer::Control {
                dialog: Some(dialog),
                ..
            } => Some(dialog.clone()),
            _ => None,
        })
        .await;
    assert_eq!(
        (&*dialog.r#type, &*dialog.message, &*dialog.default_value),
        ("prompt", "Name?", "Aurora")
    );
    let answer = DialogAnswer {
        dialog_id: Some(dialog.dialog_id),
        accept: true,
        prompt_text: Some("Borealis".to_owned()),
        ..DialogAnswer::default()
    };
    viewer.say(&FromViewer::AnswerDialog(answer)).await;
    becomes(&running, &tab, "Borealis").await;

    viewer
        .say(&FromViewer::Navigate {
            url: site.url("/files"),
        })
        .await;
    becomes(&running, &tab, "Files").await;
    viewer.follow(Duration::from_millis(300)).await;
    click(&mut viewer, 50.0, 20.0).await;
    let (chooser, accept) = viewer
        .until(|said| match said {
            FromServer::FileChooser { id, accept, .. } => Some((id.clone(), accept.clone())),
            _ => None,
        })
        .await;
    assert_eq!(accept, ".csv");
    let mut upload = running.preview.upload("thread-1", &tab, &chooser).unwrap();
    upload.file("..\\../berths.csv").await.unwrap();
    upload.write(b"1,2").await.unwrap();
    upload.finish().await.unwrap();
    becomes(&running, &tab, "berths.csv:1,2").await;

    click(&mut viewer, 50.0, 120.0).await;
    let (id, name, size) = viewer
        .until(|said| match said {
            FromServer::Download {
                id,
                file_name,
                size_bytes,
            } => Some((id.clone(), file_name.clone(), *size_bytes)),
            _ => None,
        })
        .await;
    assert_eq!((&*name, size), ("orders.csv", 3));
    let (path, _) = running.preview.download("thread-1", &tab, &id).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"a,b");
    assert!(running.preview.download("thread-2", &tab, &id).is_none());

    click(&mut viewer, 50.0, 320.0).await;
    let menu = viewer
        .until(|said| match said {
            FromServer::SelectMenu(menu) => Some(menu.clone()),
            _ => None,
        })
        .await;
    assert_eq!(menu.options.len(), 2);
    viewer
        .say(&FromViewer::ChooseOption {
            id: menu.id,
            index: 1,
        })
        .await;
    viewer
        .until(|said| matches!(said, FromServer::SelectMenuClosed { .. }).then_some(()))
        .await;

    click(&mut viewer, 50.0, 220.0).await;
    let window = viewer
        .until(|said| match said {
            FromServer::Popup { tab_id } => Some(tab_id.clone()),
            _ => None,
        })
        .await;
    becomes(&running, &window, "Next").await;
    running.preview.close_tabs(
        &serde_json::from_value(json!({ "threadId": "thread-1", "tabId": tab })).unwrap(),
    );
    while viewer.step(Duration::from_secs(5)).await {}
    assert_eq!(viewer.closed.as_ref().map(|(code, _)| *code), Some(4404));
    running.preview.close().await;
    assert!(!path.exists(), "a download outlived its tab");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs VANISH_TEST_BROWSER"]
async fn a_note_tells_what_was_marked_and_leaves_the_page_as_it_was() {
    let site = yard().await;
    let running = preview();
    let (tab, mut viewer) = opened(&running, &site.url("/"), "Yard").await;
    let marks = |said: &FromServer| match said {
        FromServer::Note {
            tool: Some(_),
            marks,
        } => Some(marks.clone()),
        _ => None,
    };
    viewer
        .say(&FromViewer::Note {
            tool: Some(NoteTool::Select),
        })
        .await;
    viewer.until(marks).await;
    click(&mut viewer, 50.0, 50.0).await;
    let marked = viewer
        .until(|said| marks(said).filter(|marks| marks.elements == 1))
        .await;
    assert!(
        marked.first.as_ref().unwrap().starts_with("button"),
        "{marked:?}"
    );
    assert_eq!(marked.style["width"], "200px");
    let red = FromViewer::NoteStyle {
        property: "background-color".to_owned(),
        value: "rgb(255, 0, 0)".to_owned(),
    };
    viewer.say(&red).await;
    viewer
        .until(|said| {
            marks(said).filter(|marks| {
                marks
                    .style
                    .get("background-color")
                    .is_some_and(|color| color == "rgb(255, 0, 0)")
            })
        })
        .await;
    viewer
        .say(&FromViewer::Note {
            tool: Some(NoteTool::Region),
        })
        .await;
    viewer.say(&mouse(MouseAction::Down, 800.0, 300.0)).await;
    viewer.say(&mouse(MouseAction::Move, 850.0, 350.0)).await;
    viewer.say(&mouse(MouseAction::Up, 900.0, 400.0)).await;
    viewer
        .until(|said| marks(said).filter(|marks| marks.regions == 1))
        .await;

    viewer.said.clear();
    viewer.say(&FromViewer::NoteDone).await;
    let note = viewer
        .until(|said| match said {
            FromServer::Noted(note) => Some(note.clone()),
            _ => None,
        })
        .await;
    assert_eq!(note.page_url, site.url("/"));
    assert_eq!(note.page_title.as_deref(), Some("Yard"));
    assert_eq!((note.elements.len(), note.regions, note.strokes), (1, 1, 0));
    let button = &note.elements[0];
    assert_eq!(button.tag_name, "button");
    assert!(button.html_preview.contains("Press"), "{button:?}");
    assert!(
        button.selector.is_some() && !button.styles.is_empty(),
        "{button:?}"
    );
    let change = &note.style_changes[0];
    assert_eq!(
        (&*change.property, &*change.value),
        ("background-color", "rgb(255, 0, 0)")
    );
    assert_eq!(change.target_id, note.element_ids[0]);
    assert!(note.picture.as_ref().unwrap().starts_with("iVBOR"));
    viewer
        .until(|said| matches!(said, FromServer::Note { tool: None, .. }).then_some(()))
        .await;

    // The page heard no click, and has its style back and nothing of ours in it.
    let read = "(() => { const button = document.querySelector('button'); return [button.textContent, button.style.backgroundColor, document.documentElement.children.length, document.adoptedStyleSheets.length]; })()";
    let state = running
        .call(
            "session-1",
            "preview_evaluate",
            json!({ "tabId": tab, "expression": read }),
        )
        .await;
    assert!(state.is_err(), "the user still has the page");
    viewer.say(&FromViewer::ReleaseControl).await;
    viewer
        .until(|said| {
            matches!(
                said,
                FromServer::Control {
                    controller: Controller::Unclaimed,
                    ..
                }
            )
            .then_some(())
        })
        .await;
    let state = running
        .call(
            "session-1",
            "preview_evaluate",
            json!({ "tabId": tab, "expression": read }),
        )
        .await
        .unwrap();
    assert_eq!(state["value"], json!(["Press", "", 2, 0]));
    running.preview.close().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs VANISH_TEST_BROWSER"]
async fn the_browser_runs_only_while_it_is_used() {
    let site = yard().await;
    let running = preview_with(Some(Duration::from_millis(300)), None);
    assert!(running.preview.processes().is_empty());
    let tab = running.open(&site.url("/")).tab_id;
    becomes(&running, &tab, "Yard").await;
    assert!(!running.preview.processes().is_empty());
    running.preview.close_thread("thread-1");
    for _ in 0..100 {
        if running.preview.processes().is_empty() {
            running.preview.close().await;
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("the browser still runs");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs VANISH_TEST_BROWSER"]
async fn a_page_nobody_looks_at_stops_drawing_until_somebody_does() {
    let site = yard().await;
    let running = preview_with(None, Some(Duration::from_millis(300)));
    let opened = running
        .call(
            "session-1",
            "preview_open",
            json!({ "url": site.url("/lively") }),
        )
        .await
        .unwrap();
    let watch = "globalThis.seen = []; document.addEventListener('visibilitychange', () => seen.push([document.visibilityState, n])); 1";
    running.value("session-1", watch).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    // The question itself wakes the page.
    let seen = running.value("session-1", "seen").await;
    assert_eq!(
        (&seen[0][0], &seen[1][0]),
        (&json!("hidden"), &json!("visible")),
        "{seen}"
    );
    assert_eq!(seen[0][1], seen[1][1], "it drew while hidden");
    let snapshot = running.snapshot("session-1", true).await;
    assert!(!snapshot.is_error);

    let mut viewer = Viewer::new(&running.preview, opened["tabId"].as_str().unwrap()).await;
    assert!(
        viewer.follow(Duration::from_secs(2)).await >= 30,
        "it draws for a viewer"
    );
    assert_eq!(
        running.value("session-1", "seen.length").await,
        2,
        "it stopped before a viewer"
    );
    viewer.say(&FromViewer::Pause).await;
    viewer.follow(Duration::from_secs(1)).await;
    viewer.say(&FromViewer::Resume).await;
    viewer.follow(Duration::from_millis(300)).await;
    let seen = running.value("session-1", "seen.length").await;
    assert_eq!(seen, 4, "a paused viewer needs no pictures");
    running.preview.close().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs VANISH_TEST_BROWSER"]
async fn a_browser_that_ends_is_started_again() {
    let site = Site::new(|_| Reply::html("<title>Here</title>")).await;
    let running = preview();
    let opened = running
        .call("session-1", "preview_open", json!({ "url": site.url("/") }))
        .await
        .unwrap();
    assert_eq!(opened["title"], "Here");
    let first = running.preview.processes();
    // The browser this test started.
    support::end(first[0]);
    for _ in 0..100 {
        let opened = running
            .call(
                "session-1",
                "preview_open",
                json!({ "url": site.url("/"), "reuseExistingTab": false }),
            )
            .await;
        if opened.is_ok_and(|opened| opened["title"] == "Here") {
            assert_ne!(running.preview.processes(), first);
            running.preview.close().await;
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("no new browser");
}
