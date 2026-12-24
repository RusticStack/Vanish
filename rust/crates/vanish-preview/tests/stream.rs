//! A tab's pictures and the user's input, over the same stream as the app.
//!
//! `VANISH_TEST_BROWSER=<chrome-headless-shell> cargo test -p vanish-preview --test stream -- --ignored`
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use std::time::Duration;

use serde_json::{Value, json};
use support::{Reply, Site, Viewer, preview, preview_with};
use vanish_preview_wire::stream::{
    ConsoleLine, Controller, DialogAnswer, Found, FromServer, FromViewer, KeyAction, MouseAction,
    MouseButton, NoteTool, Place,
};

const PAGE: &str = "<!doctype html><title>Yard</title><style>body{margin:0;font:16px Arial}</style>
<button style='position:absolute;left:0;top:0;width:200px;height:100px' onclick='this.textContent = \"Pressed\"'>Press</button>
<input style='position:absolute;left:0;top:120px;width:200px;height:40px'>
<div id=box style='position:absolute;left:300px;top:0;width:200px;height:200px;overflow:auto'><div style='height:2000px'>Tall</div></div>
<div id=mark style='position:absolute;left:600px;top:0;width:100px;height:100px;background:#fff'></div>";

const LONG: &str = "<!doctype html><title>Up</title><style>body{margin:0;font:16px Arial}#tall{height:3000px}</style>
<h1>Grain and salt</h1><p>The <b>gra</b>in of
  <i>SALT</i> and gr\u{e4}i\u{ad}n</p>
<p hidden>grain</p><div style='visibility:hidden'>grain</div><p>gra</p><p>in</p>
<form><input name=childNodes value=grain><label>A grain</label></form>
<div id=tall></div><p>Last grain</p><iframe src='/inner'></iframe><div id=box></div>
<script>
  document.querySelector('#box').attachShadow({ mode: 'open' }).innerHTML = '<p>Shadow grain</p>';
  onscroll = () => (document.title = scrollY > 1000 ? 'Down' : 'Up');
</script>";

const MENUS: &str = "<title>Menus</title><style>body{margin:0}body>*{position:absolute;left:0;width:200px;height:40px;margin:0;padding:0;border:0}</style>
<a href='/next'><b>Next</b></a><input style='top:40px' value=grain onfocus='this.select()'>
<div style='top:80px' oncontextmenu='event.preventDefault()'>Its own</div>
<iframe style='top:120px' srcdoc='<style>body{margin:0}</style><a href=\"/next\">Inner</a>'></iframe><a style='top:160px' href='javascript:alert(1)'>Script</a>
<a href='/next'><form style='position:absolute;top:200px;width:200px;height:40px'><input name=parentNode style='display:none'>Form</form></a>";

async fn yard() -> Site {
    Site::pages(&[
        ("/", PAGE),
        ("/next", "<title>Next</title><p>Next page</p><p>ΟΔΟΣ</p>"),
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
            "<title>Files</title><style>*{position:absolute;left:0;width:200px;height:50px}</style><input type=file accept='.csv' style='top:0' onchange='this.files[0].text().then(text => document.title = this.files[0].name + \":\" + text)'><a href='/orders.csv' download style='top:100px'>Save</a><a href='/next' target=_blank style='top:200px'>Window</a><select style='top:300px' onchange='document.title = this.value'><option>One<option>Two</select>",
        ),
        ("/orders.csv", "a,b"),
        ("/long", LONG),
        ("/inner", "<title>Inner</title><p>More grain</p>"),
        ("/menus", MENUS),
        (
            "/talks",
            "<title>Talks</title><script src='/talks.js'></script>",
        ),
        (
            "/talks.js",
            "console.log('Ships', 3);\nconsole.warn({ free: 2 }); new Image().src = '/lost.png';\nonclick = () => { console.info('Later'); throw new Error('Sunk'); };",
        ),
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

/// The browser draws neither page while the second waits for its process, and refuses pictures.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs VANISH_TEST_BROWSER"]
async fn a_viewer_who_comes_between_two_pages_sees_the_second() {
    // The second page belongs into the process of the page that opened its window, which has no
    // time for it.
    const OPENER: &str = "<title>Opener</title><style>button{position:absolute;left:0;width:200px;height:100px}</style>
<button style='top:0' onclick='self.child = window.open(`http://localhost:${location.port}/first`)'>Open</button>
<button style='top:100px' onclick='child.location = `${origin}/second`; setTimeout(() => { const end = Date.now() + 4000; while (Date.now() < end); }, 100)'>Go on</button>";
    // Its picture is much larger than that of the first page.
    let second = format!(
        "<title>Second</title><p>{}",
        "Three containers wait at the quay. ".repeat(200)
    );
    let site = Site::new(move |asked| match asked.path.as_str() {
        "/" => Reply::html(OPENER),
        "/second" => Reply::html(&second).after(Duration::from_millis(500)),
        _ => Reply::html("<title>First</title><h1>First</h1>"),
    })
    .await;
    let running = preview();
    let (_, mut opener) = opened(&running, &site.url("/"), "Opener").await;
    click(&mut opener, 50.0, 50.0).await;
    let window = opener
        .until(|said| match said {
            FromServer::Popup { tab_id } => Some(tab_id.clone()),
            _ => None,
        })
        .await;
    becomes(&running, &window, "First").await;
    let mut early = Viewer::new(&running.preview, &window).await;
    early.follow(Duration::from_secs(1)).await;
    let first = early.pictures.last().map(Vec::len).unwrap();
    click(&mut opener, 50.0, 150.0).await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let mut late = Viewer::new(&running.preview, &window).await;
    // This starts the pictures again too.
    early
        .say(&FromViewer::FrameCap {
            max_width: 900.0,
            max_height: 700.0,
        })
        .await;
    late.picture().await;
    becomes(&running, &window, "Second").await;
    for viewer in [&mut early, &mut late] {
        viewer.follow(Duration::from_secs(1)).await;
        let last = viewer.pictures.last().map(Vec::len).unwrap();
        assert!(last > 3 * first, "still the first page: {last}, {first}");
    }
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
    becomes(&running, &tab, "Two").await;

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

async fn finds(viewer: &mut Viewer, query: &str, step: i32) -> Found {
    viewer.said.clear();
    let query = query.to_owned();
    viewer.say(&FromViewer::Find { query, step }).await;
    viewer
        .until(|said| match said {
            FromServer::Found(found) => Some(found.clone()),
            _ => None,
        })
        .await
}

async fn released(viewer: &mut Viewer) {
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
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs VANISH_TEST_BROWSER"]
async fn a_text_is_found_wherever_the_page_shows_it() {
    let site = yard().await;
    let running = preview();
    let (tab, mut viewer) = opened(&running, &site.url("/long"), "Up").await;
    let places = |found: &Found| (found.count, found.at, found.more);
    // The heading, the two of the paragraph, the label, the last one, the shadow tree, the frame.
    assert_eq!(places(&finds(&mut viewer, "grain", 0).await), (7, 1, false));
    assert_eq!(places(&finds(&mut viewer, "GRAIN", 1).await), (7, 2, false));
    assert_eq!(places(&finds(&mut viewer, "gr", 0).await), (8, 2, false));
    assert_eq!(places(&finds(&mut viewer, "grain", 1).await), (7, 3, false));
    assert_eq!(places(&finds(&mut viewer, "grain", 1).await), (7, 4, false));
    becomes(&running, &tab, "Up").await;
    assert_eq!(places(&finds(&mut viewer, "grain", 1).await), (7, 5, false));
    becomes(&running, &tab, "Down").await;
    assert_eq!(places(&finds(&mut viewer, "grain", 1).await), (7, 6, false));
    assert_eq!(places(&finds(&mut viewer, "grain", 1).await), (7, 7, false));
    assert_eq!(places(&finds(&mut viewer, "grain", 1).await), (7, 1, false));
    becomes(&running, &tab, "Up").await;
    assert_eq!(
        places(&finds(&mut viewer, "of salt", 0).await),
        (1, 1, false)
    );
    assert_eq!(
        places(&finds(&mut viewer, "(grain", 0).await),
        (0, 0, false)
    );
    assert_eq!(places(&finds(&mut viewer, " ", 0).await), (0, 0, false));
    assert_eq!(finds(&mut viewer, "", 0).await, Found::default());

    // Another document has no matches of the one before.
    finds(&mut viewer, "grain", 0).await;
    viewer.said.clear();
    let url = site.url("/next");
    viewer.say(&FromViewer::Navigate { url }).await;
    let forgotten = FromServer::Found(Found::default());
    viewer
        .until(|said| (*said == forgotten).then_some(()))
        .await;
    becomes(&running, &tab, "Next").await;

    // Nothing of ours stays in the page.
    assert_eq!(places(&finds(&mut viewer, "page", 0).await), (1, 1, false));
    // The last letter is another one at the end of a word.
    assert_eq!(places(&finds(&mut viewer, "ΟΔΟΣ", 0).await), (1, 1, false));
    released(&mut viewer).await;
    let read = "[CSS.highlights.size, document.adoptedStyleSheets.length, typeof vanishFind]";
    let input = json!({ "tabId": tab, "expression": read });
    let state = running.call("session-1", "preview_evaluate", input).await;
    assert_eq!(state.unwrap()["value"], json!([0, 0, "undefined"]));
    running.preview.close().await;
}

async fn right_click(viewer: &mut Viewer, x: f64, y: f64) {
    for (action, buttons) in [(MouseAction::Down, 2), (MouseAction::Up, 0)] {
        let click = FromViewer::Mouse {
            action,
            x,
            y,
            button: MouseButton::Right,
            buttons,
            click_count: Some(1),
            modifiers: 0,
        };
        viewer.say(&click).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs VANISH_TEST_BROWSER"]
async fn a_right_click_tells_what_is_there_unless_the_page_keeps_it() {
    let site = yard().await;
    let running = preview();
    let (_, mut viewer) = opened(&running, &site.url("/menus"), "Menus").await;
    let next = Some(site.url("/next"));
    let empty = Place::default();
    let places = [
        (
            20.0,
            Place {
                link: next.clone(),
                ..empty.clone()
            },
        ),
        (
            60.0,
            Place {
                selected: true,
                editable: true,
                ..empty.clone()
            },
        ),
        (
            130.0,
            Place {
                link: next.clone(),
                ..empty.clone()
            },
        ),
        (170.0, empty.clone()),
        (
            220.0,
            Place {
                link: next,
                ..empty.clone()
            },
        ),
        (400.0, empty),
    ];
    for (y, wanted) in places {
        // The page has a menu of its own there: nothing is told.
        right_click(&mut viewer, 15.0, 100.0).await;
        right_click(&mut viewer, 15.0, y).await;
        let told = viewer
            .until(|said| match said {
                FromServer::Place(place) => Some(place.clone()),
                _ => None,
            })
            .await;
        assert_eq!(
            told,
            Place {
                x: 15.0,
                y,
                ..wanted
            }
        );
        viewer.said.clear();
    }
    running.preview.close().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs VANISH_TEST_BROWSER"]
async fn the_user_takes_a_picture_and_a_video_along() {
    let site = yard().await;
    let running = preview();
    let (tab, mut viewer) = opened(&running, &site.url("/lively"), "Lively").await;
    released(&mut viewer).await;
    viewer.say(&FromViewer::Shoot).await;
    let picture = viewer
        .until(|said| match said {
            FromServer::Shot { picture } => Some(picture.clone()),
            _ => None,
        })
        .await;
    assert!(picture.starts_with("iVBOR"), "not a PNG");

    let recording =
        |on| move |said: &FromServer| (*said == FromServer::Recording { on }).then_some(());
    viewer.say(&FromViewer::Record { on: true }).await;
    viewer.until(recording(true)).await;
    // Whoever comes later knows of it, and an agent neither ends it nor gets its video.
    let mut other = Viewer::new(&running.preview, &tab).await;
    other.until(recording(true)).await;
    for tool in ["preview_recording_start", "preview_recording_stop"] {
        let refused = running
            .call("session-1", tool, json!({ "tabId": tab }))
            .await;
        assert!(refused.is_err(), "{tool}: {refused:?}");
    }
    viewer.follow(Duration::from_secs(1)).await;
    viewer.said.clear();
    viewer.say(&FromViewer::Record { on: false }).await;
    let (id, name, bytes) = viewer
        .until(|said| match said {
            FromServer::Download {
                id,
                file_name,
                size_bytes,
            } => Some((id.clone(), file_name.clone(), *size_bytes)),
            _ => None,
        })
        .await;
    viewer.until(recording(false)).await;
    let (path, _) = running.preview.download("thread-1", &tab, &id).unwrap();
    assert_eq!(std::fs::metadata(&path).unwrap().len(), bytes);
    assert!(bytes > 1000, "{name} has {bytes} bytes");
    assert!(name.starts_with("recording."), "{name}");

    viewer.said.clear();
    viewer.say(&FromViewer::Record { on: false }).await;
    let why = viewer
        .until(|said| match said {
            FromServer::Failed { message } => Some(message.clone()),
            _ => None,
        })
        .await;
    assert!(why.contains("No recording is active"), "{why}");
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
        viewer.follow(Duration::from_secs(2)).await >= 10,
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

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs VANISH_TEST_BROWSER"]
async fn the_console_is_told_to_a_viewer_who_asks() {
    async fn lines(viewer: &mut Viewer, count: usize) -> Vec<ConsoleLine> {
        let mut all = Vec::new();
        while all.len() < count {
            let told = viewer.until(|said| match said {
                FromServer::Console { lines } => Some(lines.clone()),
                _ => None,
            });
            all.extend(told.await);
        }
        all
    }
    let site = yard().await;
    let running = preview();
    let (_tab, mut viewer) = opened(&running, &site.url("/talks"), "Talks").await;
    viewer.say(&FromViewer::Console { after: Some(0) }).await;
    let first = lines(&mut viewer, 3).await;
    let script = |place: &str| Some(format!("{}:{place}", site.url("/talks.js")));
    let start = first[0].number;
    let line = |number, level: &str, text: &str, place| ConsoleLine {
        number: start + number,
        level: level.to_owned(),
        text: text.to_owned(),
        place,
    };
    assert_eq!(
        first[..2],
        [
            line(0, "log", "Ships 3", script("1:9")),
            line(1, "warning", "{free: 2}", script("2:9")),
        ]
    );
    assert_eq!(first[2].level, "error");
    let lost = first[2].place.as_deref().unwrap();
    assert!(lost.starts_with(&site.url("/lost.png")), "{lost}");

    viewer.said.clear();
    click(&mut viewer, 300.0, 300.0).await;
    let new = lines(&mut viewer, 2).await;
    assert_eq!(new[0], line(3, "info", "Later", script("3:27")));
    assert_eq!((new[1].number, new[1].level.as_str()), (start + 4, "error"));
    assert!(new[1].text.starts_with("Uncaught Error: Sunk"), "{new:?}");
    assert_eq!(new[1].place, script("3:48"));

    // Who comes back gets only what is new to them.
    viewer.say(&FromViewer::Console { after: None }).await;
    click(&mut viewer, 300.0, 300.0).await;
    viewer.follow(Duration::from_millis(500)).await;
    viewer.said.clear();
    let after = Some(start + 4);
    viewer.say(&FromViewer::Console { after }).await;
    let missed = lines(&mut viewer, 2).await;
    let numbers: Vec<_> = missed.iter().map(|line| line.number - start).collect();
    assert_eq!(numbers, [5, 6]);
    running.preview.close().await;
}
