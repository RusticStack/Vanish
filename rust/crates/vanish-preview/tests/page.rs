//! The page layer against the real browser and invented pages.
//!
//! `VANISH_TEST_BROWSER=<chrome-headless-shell> cargo test -p vanish-preview --test page -- --ignored`
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::json;
use support::{Reply, Site, executable};
use vanish_preview::browser::{Browser, BrowserOptions};
use vanish_preview::page::{
    Button, Observer, Page, PageError, PageEvent, PageOptions, Progress, Size, WaitUntil,
};
use vanish_preview::{identity, launch};

const PATIENCE: Duration = Duration::from_secs(15);

struct Running {
    browser: Browser,
    folder: tempfile::TempDir,
}

async fn started() -> Running {
    started_with(None).await
}

async fn started_with(switch: Option<String>) -> Running {
    let folder = tempfile::tempdir().unwrap();
    let user_data = folder.path().join("user");
    let agent = identity::user_agent("159.0.8154.112");
    let mut arguments = launch::arguments(&user_data, agent.as_deref());
    arguments.extend(switch.map(Into::into));
    let browser = Browser::start(BrowserOptions {
        executable: &executable(),
        arguments,
        temporary: vec![user_data],
        downloads: folder.path().join("downloads"),
        page: Box::new(|version| PageOptions {
            viewport: Size {
                width: 1280,
                height: 800,
            },
            scale: 2.0,
            identity: identity::chrome_identity(version, ""),
            scripts: vec![],
        }),
    })
    .await
    .map_err(|error| format!("{error}: {}", error.output))
    .unwrap();
    Running { browser, folder }
}

#[derive(Default)]
struct Notes(Mutex<Vec<String>>);

impl Observer for Notes {
    fn page(&self, event: PageEvent<'_>) {
        let note = match event {
            PageEvent::Console { level, text, .. } => format!("{level}: {text}"),
            PageEvent::Dialog(dialog) => format!("{} {}", dialog.kind, dialog.message),
            PageEvent::Response { status, method, .. } => format!("{method} {status}"),
            PageEvent::RequestFailed { error, .. } => format!("failed {error}"),
            PageEvent::Loaded => "loaded".to_owned(),
            PageEvent::Popup(window) => format!("popup {}", window.take().url()),
            PageEvent::Download(download) => format!("download {}", download.suggested_name),
            PageEvent::Crashed => "crashed".to_owned(),
            PageEvent::Closed => "closed".to_owned(),
            _ => return,
        };
        self.0.lock().unwrap().push(note);
    }
}

impl Notes {
    async fn until(&self, wanted: &str) {
        for _ in 0..200 {
            if self
                .0
                .lock()
                .unwrap()
                .iter()
                .any(|note| note.contains(wanted))
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("no {wanted} in {:?}", self.0.lock().unwrap());
    }
}

async fn click(page: &Page, selector: &str, timeout: Duration) -> Result<(), PageError> {
    let progress = Progress::new("locator.click", timeout);
    progress
        .run(async {
            let selector = page.selector(selector).await?;
            page.click(&selector, Button::Left, 1, &progress).await
        })
        .await
}

async fn aria(page: &Page) -> String {
    let progress = Progress::new("page.ariaSnapshot", PATIENCE);
    progress.run(page.aria_snapshot(&progress)).await.unwrap()
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs VANISH_TEST_BROWSER"]
async fn a_page_opens_answers_and_takes_a_click() {
    let site = Site::pages(&[
        (
            "/",
            "<!doctype html><title>Shop</title><h1>Fruit</h1>\
             <button onclick=\"document.title='Bought'; this.textContent='Thanks'\">Buy</button>\
             <a href='/next'>Next</a><iframe src='/inner' title='Inner'></iframe>\
             <script>console.log('hello', {a: 1, b: [1, 2]}, null, undefined)</script>",
        ),
        (
            "/inner",
            "<button onclick=\"this.textContent='Inside'\">In</button>",
        ),
        ("/next", "<title>Next</title><p>Second</p>"),
    ])
    .await;
    let running = started().await;
    let page = running.browser.new_page(None).await.unwrap();
    let notes = Arc::new(Notes::default());
    page.observe(notes.clone());
    page.goto(&site.url("/"), WaitUntil::Load, PATIENCE)
        .await
        .unwrap();
    assert_eq!(page.title().await, "Shop");
    let tree = aria(&page).await;
    println!("{tree}");
    assert!(
        tree.contains("heading \"Fruit\" [level=1] [ref=e2]"),
        "{tree}"
    );
    assert!(tree.contains("button \"In\" [ref=f1e2]"), "{tree}");
    notes
        .until("log: hello {a: 1, b: Array(2)} null undefined")
        .await;

    click(&page, "role=button[name=\"Buy\"]", PATIENCE)
        .await
        .unwrap();
    assert_eq!(page.title().await, "Bought");
    click(&page, "aria-ref=f1e2", PATIENCE).await.unwrap();
    let tree = aria(&page).await;
    assert!(tree.contains("button \"Inside\""), "{tree}");

    // The click waits for the navigation it starts.
    click(&page, "text=Next", PATIENCE).await.unwrap();
    assert_eq!(page.url(), site.url("/next"));
    page.wait_for_load(WaitUntil::Load, PATIENCE).await.unwrap();
    assert_eq!(page.title().await, "Next");
    assert!(page.go(-1, WaitUntil::Load, PATIENCE).await.unwrap());
    assert_eq!(page.url(), site.url("/"));
    assert!(!page.go(5, WaitUntil::Load, PATIENCE).await.unwrap());
    running.browser.close().await;
    notes.until("closed").await;
    drop(running.folder);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs VANISH_TEST_BROWSER"]
async fn only_a_page_of_this_computer_reaches_its_servers() {
    let server =
        Site::new(|_| Reply::html("Orders").header("access-control-allow-origin", "*")).await;
    let asks = format!(
        "<title>Asks</title><script>fetch('{}').then(() => 'read', () => 'refused')\
         .then(answer => document.title = answer)</script>",
        server.url("/orders")
    );
    let site = || {
        let asks = asks.clone();
        Site::new(move |_| Reply::html(&asks))
    };
    let (website, local) = (site().await, site().await);
    // The browser takes this one for a server of the internet.
    let public = format!(
        "--ip-address-space-overrides=127.0.0.1:{}=public",
        website.port
    );
    let running = started_with(Some(public)).await;
    let incognito = running.browser.new_context().await.unwrap();
    for context in [None, Some(&*incognito)] {
        for (site, answer) in [(&website, "refused"), (&local, "read")] {
            server.asked.lock().unwrap().clear();
            let page = running.browser.new_page(context).await.unwrap();
            page.goto(&site.url("/"), WaitUntil::Load, PATIENCE)
                .await
                .unwrap();
            let mut title = page.title().await;
            for _ in 0..200 {
                if title != "Asks" {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
                title = page.title().await;
            }
            assert_eq!(title, answer, "{context:?}");
            let came = !server.asked.lock().unwrap().is_empty();
            assert_eq!(came, answer == "read", "{context:?}");
        }
    }
    running.browser.close().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs VANISH_TEST_BROWSER"]
async fn a_click_says_why_it_could_not_happen() {
    let site = Site::pages(&[(
        "/",
        "<button disabled>Off</button><div style='position:relative'><button id=under>Under</button>\
         <div id=cover style='position:absolute;inset:0'></div></div><p>one</p><p>two</p>",
    )])
    .await;
    let running = started().await;
    let page = running.browser.new_page(None).await.unwrap();
    page.goto(&site.url("/"), WaitUntil::Load, PATIENCE)
        .await
        .unwrap();
    let short = Duration::from_millis(600);
    for (selector, reason) in [
        ("text=Off", "element is not enabled"),
        (
            "#under",
            "<div id=\"cover\"></div> intercepts pointer events",
        ),
        ("#none", "waiting for locator('#none')"),
    ] {
        match click(&page, selector, short).await {
            Err(PageError::Timeout { message, log }) => {
                assert_eq!(message, "locator.click: Timeout 600ms exceeded.");
                assert!(log.iter().any(|line| line.contains(reason)), "{log:#?}");
            }
            other => panic!("{other:?}"),
        }
    }
    let error = click(&page, "p", short).await.unwrap_err().to_string();
    assert!(
        error.contains("strict mode violation: locator('p') resolved to 2 elements"),
        "{error}"
    );
    let error = click(&page, "p[", short).await.unwrap_err().to_string();
    assert!(error.contains("Unexpected token"), "{error}");
    running.browser.close().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs VANISH_TEST_BROWSER"]
async fn fields_lists_drags_and_frames_of_other_sites_work() {
    let inner = "<title>Other</title><style>button{margin:40px}</style><button onclick=\"this.textContent='Reached'\">Deep</button>\
        <input id=deep aria-label=Deep>";
    let site = Site::new(move |asked| {
        let port = asked.headers.get("host").unwrap().rsplit(':').next().unwrap().to_owned();
        match asked.path.as_str() {
            "/inner" => support::Reply::html(inner),
            _ => support::Reply::html(&format!(
                "<input id=name aria-label=Name><select id=size><option value=s>Small</option><option value=l>Large</option></select>\
                 <div id=from draggable=true style='width:60px;height:30px'>Drag me</div>\
                 <div id=to style='width:200px;height:60px' ondragover='event.preventDefault()' ondrop=\"event.preventDefault(); this.textContent='Dropped'\">Here</div>\
                 <iframe src='http://localhost:{port}/inner' style='margin:30px;border:5px solid' width=400 height=200></iframe>"
            )),
        }
    })
    .await;
    let running = started().await;
    let page = running.browser.new_page(None).await.unwrap();
    page.goto(&site.url("/"), WaitUntil::Load, PATIENCE)
        .await
        .unwrap();
    let progress = Progress::new("test", PATIENCE);
    let name = page.selector("#name").await.unwrap();
    let field = page.attached(&name, &progress).await.unwrap();
    page.fill(&field, "Ada", &progress).await.unwrap();
    page.focus(&field, false).await.unwrap();
    page.keyboard().press("End").await.unwrap();
    page.keyboard().write(" Löwe!").await.unwrap();
    let size = page.selector("#size").await.unwrap();
    let chosen = page
        .select(&size, &json!([{ "valueOrLabel": "Large" }]), &progress)
        .await
        .unwrap();
    assert_eq!(chosen, ["l"]);
    let (from, to) = (
        page.selector("#from").await.unwrap(),
        page.selector("#to").await.unwrap(),
    );
    page.drag(&from, &to, 5, &progress).await.unwrap();
    click(
        &page,
        "iframe >> internal:control=enter-frame >> text=Deep",
        PATIENCE,
    )
    .await
    .unwrap();
    let tree = aria(&page).await;
    println!("{tree}");
    for part in [
        "Ada Löwe!",
        "Dropped",
        "option \"Large\" [selected]",
        "button \"Reached\"",
    ] {
        assert!(tree.contains(part), "{part} in {tree}");
    }
    running.browser.close().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs VANISH_TEST_BROWSER"]
async fn dialogs_windows_downloads_and_errors_are_reported() {
    let site = Site::new(|asked| match asked.path.as_str() {
        "/file" => support::Reply::of("application/octet-stream", b"contents")
            .header("content-disposition", "attachment; filename=\"a.bin\""),
        "/window" => support::Reply::html("<title>Window</title>"),
        "/empty" => support::Reply::html("").status(204),
        _ => support::Reply::html(
            "<button onclick=\"alert('Sure?'); document.title='Answered'\">Ask</button>\
             <a href=/window target=_blank>Open</a><a href=/file>File</a><a href=/file target=_blank>File in window</a><a href=/empty>Empty</a>",
        ),
    })
    .await;
    let running = started().await;
    let context = running.browser.new_context().await.unwrap();
    let page = running.browser.new_page(Some(&context)).await.unwrap();
    let notes = Arc::new(Notes::default());
    page.observe(notes.clone());
    page.goto(&site.url("/"), WaitUntil::Load, PATIENCE)
        .await
        .unwrap();

    let asking = page.clone();
    let ask = tokio::spawn(async move { click(&asking, "text=Ask", PATIENCE).await });
    notes.until("alert Sure?").await;
    assert_eq!(
        page.with_dialog(|dialog| dialog.message.to_owned()),
        Some("Sure?".to_owned())
    );
    page.answer_dialog(true, None).await.unwrap();
    ask.await.unwrap().unwrap();
    assert_eq!(page.title().await, "Answered");

    click(&page, "text=Open", PATIENCE).await.unwrap();
    notes.until("popup ").await;
    let pages = running.browser.pages(Some(&context));
    assert_eq!(pages.len(), 2);
    let window = pages.iter().find(|other| !other.is(&page)).unwrap();
    assert_eq!(window.url(), site.url("/window"));
    window.close(true);
    window.closed().await;

    click(&page, "text=/^File$/", PATIENCE).await.unwrap();
    notes.until("download a.bin").await;
    click(&page, "text=Empty", PATIENCE).await.unwrap();
    assert_eq!(page.url(), site.url("/"));
    let refused = page
        .goto("http://127.0.0.1:1/", WaitUntil::Load, PATIENCE)
        .await;
    println!("{refused:?}");
    assert!(refused.unwrap_err().to_string().contains("net::ERR_"));
    println!("{:#?}", notes.0.lock().unwrap());
    running.browser.close().await;
    assert!(running.browser.is_closed());
}
