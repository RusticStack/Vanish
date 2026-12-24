//! The protections of the README's list that need a browser to be seen, one test for each.
//!
//! `VANISH_TEST_BROWSER=<chrome-headless-shell> cargo test -p vanish-preview --test protect -- --ignored`
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use std::path::Path;
use std::time::Duration;

use serde_json::json;
use support::{Reply, Site, Viewer, preview};
use vanish_preview::{ToolContent, launch};
use vanish_preview_wire::stream::FromViewer;

#[test]
fn no_switch_weakens_the_browser() {
    let arguments = launch::arguments(Path::new("folder"), Some("agent"));
    let all = arguments
        .iter()
        .map(|argument| argument.to_string_lossy())
        .collect::<Vec<_>>()
        .join(" ");
    for weak in [
        "--no-sandbox",
        "--disable-setuid-sandbox",
        "--single-process",
        "--no-zygote",
        "--disable-web-security",
        "--allow-file-access",
        "--ignore-certificate-errors",
        "--disable-site-isolation",
        "--remote-debugging-port",
        "--remote-allow-origins",
        "IsolateOrigins",
        "site-per-process",
    ] {
        assert!(!all.contains(weak), "{weak} in {all}");
    }
    assert!(all.contains("--remote-debugging-pipe"));
}

fn a_file() -> &'static str {
    if cfg!(windows) {
        "file:///C:/Windows/win.ini"
    } else {
        "file:///etc/hosts"
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs VANISH_TEST_BROWSER"]
async fn a_page_reaches_no_file_and_no_page_of_the_browser() {
    let site = Site::new(|asked| match &*asked.path {
        "/away" => Reply::html("").status(302).header("location", a_file()),
        _ => Reply::html("<title>Page</title><p>Still here</p>"),
    })
    .await;
    let running = preview();
    running
        .call("one", "preview_open", json!({ "url": site.url("/") }))
        .await
        .unwrap();
    let here = json!(site.url("/"));
    for address in [
        a_file(),
        "chrome://version",
        "view-source:http://localhost/",
        "data:text/html,x",
    ] {
        for attempt in [
            format!("location.href = '{address}'; 1"),
            format!(
                "{{ const link = document.createElement('a'); link.href = '{address}'; document.body.append(link); link.click(); }} 1"
            ),
            format!("window.open('{address}', '_self'); 1"),
        ] {
            running.value("one", &attempt).await;
            tokio::time::sleep(Duration::from_millis(100)).await;
            assert_eq!(
                running.value("one", "location.href").await,
                here,
                "{attempt}"
            );
        }
    }
    let read = format!(
        "Promise.all([fetch('{0}').then(() => 'read', () => 'refused'), new Promise(done => {{ const image = new Image(); image.onload = () => done('read'); image.onerror = () => done('refused'); image.src = '{0}'; }})])",
        a_file()
    );
    assert_eq!(
        running.value("one", &read).await,
        json!(["refused", "refused"])
    );
    let sent = running
        .call(
            "one",
            "preview_navigate",
            json!({ "url": site.url("/away") }),
        )
        .await
        .unwrap_err();
    assert!(sent.contains("ERR_UNSAFE_REDIRECT"), "{sent}");

    // Nor do the agent, the user's address bar and the app.
    let agent = running
        .call("one", "preview_navigate", json!({ "url": a_file() }))
        .await
        .unwrap_err();
    assert!(agent.contains("unsupported-protocol"), "{agent}");
    let input = serde_json::from_value(json!({ "threadId": "thread-1", "url": a_file() })).unwrap();
    assert!(running.preview.open(input).is_err());
    let tab = running.open(&site.url("/")).tab_id;
    let mut viewer = Viewer::new(&running.preview, &tab).await;
    viewer.picture().await;
    viewer.say(&FromViewer::TakeControl).await;
    viewer
        .say(&FromViewer::Navigate {
            url: a_file().to_owned(),
        })
        .await;
    viewer.follow(Duration::from_millis(500)).await;
    let status = running
        .call("two", "preview_status", json!({ "tabId": tab }))
        .await
        .unwrap();
    assert_eq!(status["url"], here);
    running.preview.close().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs VANISH_TEST_BROWSER"]
async fn an_agent_acts_only_in_its_own_tabs() {
    let site = Site::new(|_| Reply::html("<title>Page</title><button>Go</button>")).await;
    let running = preview();
    let opened = running
        .call("one", "preview_open", json!({ "url": site.url("/") }))
        .await
        .unwrap();
    let tab = opened["tabId"].as_str().unwrap();
    let act = json!({ "action": "click", "selector": "button", "tabId": tab });
    let other = running
        .call("two", "preview_act", act.clone())
        .await
        .unwrap_err();
    assert!(
        other.contains("belongs to another agent session"),
        "{other}"
    );
    let navigate = json!({ "url": site.url("/b"), "tabId": tab });
    assert!(
        running
            .call("two", "preview_navigate", navigate)
            .await
            .is_err()
    );
    // Nor when it is the only tab there is. Reading it is allowed.
    let unnamed = json!({ "action": "click", "selector": "button" });
    assert!(running.call("two", "preview_act", unnamed).await.is_err());
    assert!(!running.snapshot("two", false).await.is_error);
    let mut elsewhere = support::caller("one");
    elsewhere.thread_id = vanish_contracts::ThreadId::new("thread-2").unwrap();
    let answer = running.preview.tool(&elsewhere, "preview_act", act).await;
    assert!(answer.is_error);
    running.preview.close().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs VANISH_TEST_BROWSER"]
async fn tabs_are_limited() {
    let site = Site::new(|_| Reply::html("<title>Page</title>")).await;
    let running = preview();
    let open = json!({ "url": site.url("/"), "reuseExistingTab": false });
    for _ in 0..8 {
        running
            .call("one", "preview_open", open.clone())
            .await
            .unwrap();
    }
    let ninth = running
        .call("one", "preview_open", open.clone())
        .await
        .unwrap_err();
    assert!(
        ninth.starts_with("Too many server browser tabs are open."),
        "{ninth}"
    );
    running.call("two", "preview_open", open).await.unwrap();
    running.preview.close().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs VANISH_TEST_BROWSER"]
async fn profiles_do_not_share_cookies_and_can_be_cleared() {
    let site = Site::new(|_| Reply::html("<title>Page</title>")).await;
    let running = preview();
    let open = |profile: &str| json!({ "url": site.url("/"), "reuseExistingTab": false, "profileId": profile });
    running
        .call("one", "preview_open", open("default"))
        .await
        .unwrap();
    let set = "document.cookie = 'who=ada; max-age=600'; localStorage.who = 'ada'; [document.cookie, localStorage.who]";
    let read = "[document.cookie, localStorage.who ?? null]";
    assert_eq!(running.value("one", set).await, json!(["who=ada", "ada"]));
    running
        .call("two", "preview_open", open("default"))
        .await
        .unwrap();
    assert_eq!(running.value("two", read).await, json!(["who=ada", "ada"]));
    running
        .call("three", "preview_open", open("incognito"))
        .await
        .unwrap();
    assert_eq!(running.value("three", read).await, json!(["", null]));
    // Each private tab is alone.
    running.value("three", set).await;
    running
        .call("four", "preview_open", open("incognito"))
        .await
        .unwrap();
    assert_eq!(running.value("four", read).await, json!(["", null]));

    running.preview.clear_profile("default").await.unwrap();
    running
        .call("five", "preview_open", open("default"))
        .await
        .unwrap();
    assert_eq!(running.value("five", read).await, json!(["", null]));
    running.preview.close().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs VANISH_TEST_BROWSER"]
async fn a_password_is_neither_told_nor_drawn() {
    // The two pages differ only in the letters of the password, not in their number.
    let site = Site::new(|asked| {
        let secret = if asked.path == "/a" { "first-secret-7" } else { "other-secret-9" };
        Reply::html(&format!(
            "<title>Sign in</title><label>Password <input id=p type=password value='{secret}'></label><script>document.title = 'Sign in'</script>"
        ))
    })
    .await;
    let running = preview();
    let mut pictures = Vec::new();
    for path in ["/a", "/b"] {
        running
            .call("one", "preview_open", json!({ "url": site.url(path) }))
            .await
            .unwrap();
        let answer = running.snapshot("one", true).await;
        for part in &answer.content {
            match part {
                ToolContent::Text(text) => {
                    assert!(!text.contains("secret"), "{text}");
                }
                ToolContent::Image(picture) => pictures.push(picture.clone()),
            }
        }
        let value = running
            .value("one", "document.querySelector('#p').value.length")
            .await;
        assert_eq!(value, 14, "the page kept its own value");
    }
    assert_eq!(pictures.len(), 2);
    assert!(
        pictures[0] == pictures[1],
        "the picture tells the passwords apart"
    );
    running.preview.close().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs VANISH_TEST_BROWSER"]
async fn a_download_stays_in_its_folder_and_goes_with_its_tab() {
    let site = Site::new(|asked| match &*asked.path {
        "/file" => Reply::of("application/octet-stream", b"planted").header(
            "content-disposition",
            "attachment; filename=\"..\\\\..\\\\evil.exe\"",
        ),
        _ => Reply::html("<title>Page</title><a href=/file>Get</a>"),
    })
    .await;
    let running = preview();
    let opened = running
        .call("one", "preview_open", json!({ "url": site.url("/") }))
        .await
        .unwrap();
    let tab = opened["tabId"].as_str().unwrap().to_owned();
    running
        .call(
            "one",
            "preview_act",
            json!({ "action": "click", "selector": "a" }),
        )
        .await
        .unwrap();
    let mut file = None;
    for _ in 0..100 {
        let status = running
            .call("one", "preview_status", json!({}))
            .await
            .unwrap();
        if let Some(saved) = status["downloads"].get(0) {
            file = Some(saved.clone());
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let file = file.expect("the download is listed");
    let path = Path::new(file["path"].as_str().unwrap()).to_owned();
    let inside = running.folder.path().canonicalize().unwrap();
    assert!(
        path.canonicalize().unwrap().starts_with(&inside),
        "{}",
        path.display()
    );
    let name = path.file_name().unwrap().to_string_lossy().into_owned();
    assert!(
        !name.contains(['/', '\\']) && !name.contains(".."),
        "{name}"
    );
    let relative = json!({ "action": "upload", "selector": "a", "paths": ["../secret"] });
    let refused = running
        .call("one", "preview_act", relative)
        .await
        .unwrap_err();
    assert!(refused.contains("absolute"), "{refused}");
    running
        .call("one", "vanish_preview_close", json!({ "tabId": tab }))
        .await
        .unwrap();
    running.preview.close().await;
    assert!(!path.exists());
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs VANISH_TEST_BROWSER"]
async fn nothing_is_left_after_the_end() {
    let site = Site::new(|_| Reply::html("<title>Page</title>")).await;
    let running = preview();
    let open = json!({ "url": site.url("/"), "profileId": "incognito" });
    running.call("one", "preview_open", open).await.unwrap();
    let processes = running.preview.processes();
    assert!(!processes.is_empty());
    running.preview.close().await;
    assert!(running.preview.processes().is_empty());
    assert!(
        running
            .call("one", "preview_open", json!({ "url": site.url("/") }))
            .await
            .is_err()
    );
    running.preview.clean().await.unwrap();
    // A folder of a private browser would show up here.
    let left: Vec<_> = walk(running.folder.path());
    assert!(
        left.iter().all(|path| !path.contains("Cookies")),
        "{left:?}"
    );
}

fn walk(folder: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    entries
        .flatten()
        .flat_map(|entry| {
            let path = entry.path();
            if path.is_dir() {
                walk(&path)
            } else {
                vec![path.to_string_lossy().into_owned()]
            }
        })
        .collect()
}
