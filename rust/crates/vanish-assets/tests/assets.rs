//! The methods and the HTTP answers together, over real files.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};

use bytes::Bytes;
use http::{Request, Response, StatusCode};
use http_body_util::{BodyExt as _, Full};
use serde_json::{Value, json};
use vanish_assets::{Assets, BoxFuture, Config, Host, HostError, ProjectIcon, extracted_text_path};
use vanish_contracts::{ChatAttachment, ThreadId, TurnItemId};

#[derive(Default)]
struct Records {
    root: String,
    output: Mutex<Option<Value>>,
}

impl Host for Records {
    fn workspace_root<'a>(
        &'a self,
        thread_id: &'a ThreadId,
    ) -> BoxFuture<'a, Result<Option<String>, HostError>> {
        let root = (thread_id.as_str() == "thread-1").then(|| self.root.clone());
        Box::pin(async move { Ok(root) })
    }

    fn project_icon<'a>(
        &'a self,
        cwd: &'a str,
    ) -> BoxFuture<'a, Result<Option<ProjectIcon>, HostError>> {
        let icon = (cwd == self.root).then(ProjectIcon::default);
        Box::pin(async move { Ok(icon) })
    }

    fn tool_output<'a>(
        &'a self,
        _: &'a ThreadId,
        _: &'a TurnItemId,
    ) -> BoxFuture<'a, Result<Option<Value>, HostError>> {
        let output = self.output.lock().expect("lock").clone();
        Box::pin(async move { Ok(output) })
    }
}

struct World {
    _dir: tempfile::TempDir,
    project: String,
    attachments: String,
    host: Arc<Records>,
    assets: Assets,
}

fn world() -> World {
    let dir = tempfile::tempdir().expect("a folder");
    let folder = |name: &str| {
        let path = dir.path().join(name);
        fs::create_dir_all(&path).expect("a folder");
        path.to_str().expect("a plain path").to_owned()
    };
    let (project, attachments) = (folder("project"), folder("state/attachments"));
    let host = Arc::new(Records {
        root: project.clone(),
        output: Mutex::default(),
    });
    let config = Config {
        home: folder("home"),
        state_dir: folder("state"),
        secrets_dir: folder("state/secrets"),
        attachments_dir: attachments.clone(),
    };
    let assets = Assets::new(config, &[7; 32], host.clone()).expect("assets");
    World {
        _dir: dir,
        project,
        attachments,
        host,
        assets,
    }
}

struct Answer {
    status: StatusCode,
    headers: http::HeaderMap,
    body: Vec<u8>,
}

impl Answer {
    fn header(&self, name: &str) -> &str {
        self.headers
            .get(name)
            .map_or("", |value| value.to_str().expect("text"))
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

async fn read(response: Response<vanish_http::Body>) -> Answer {
    let (parts, body) = response.into_parts();
    Answer {
        status: parts.status,
        headers: parts.headers,
        body: body.collect().await.expect("a body").to_bytes().to_vec(),
    }
}

impl World {
    fn put(&self, name: &str, content: impl AsRef<[u8]>) {
        fs::write(Path::new(&self.project).join(name), content).expect("a file");
    }

    fn stored(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(&self.attachments)
            .expect("the folder")
            .map(|entry| {
                entry
                    .expect("an entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        names.sort();
        names
    }

    async fn url(&self, resource: Value) -> Result<Value, Value> {
        let input = serde_json::from_value(json!({"resource": resource})).expect("a resource");
        match self.assets.create_url(input).await {
            Ok(url) => Ok(serde_json::to_value(url).expect("JSON")),
            Err(error) => Err(serde_json::to_value(error).expect("JSON")),
        }
    }

    async fn request(&self, method: &str, url: &str, headers: &[(&str, &str)]) -> Answer {
        let mut request = Request::builder().method(method).uri(url);
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let request = request.body(Full::new(Bytes::new())).expect("a request");
        read(self.assets.answer(request).await).await
    }

    async fn get(&self, url: &str) -> Answer {
        self.request("GET", url, &[]).await
    }

    async fn upload_url(&self, name: &str, mime_type: &str, size: usize) -> (String, String) {
        let input = json!({"type": "file", "name": name, "mimeType": mime_type, "sizeBytes": size});
        let url = self
            .assets
            .create_upload_url(serde_json::from_value(input).expect("an upload"))
            .await
            .expect("an address");
        (url.attachment_id, url.relative_url)
    }

    async fn upload(&self, url: &str, body: &'static [u8], length: usize) -> Answer {
        let request = Request::post(url)
            .header("content-length", length)
            .body(Full::new(Bytes::from_static(body)))
            .expect("a request");
        read(self.assets.answer(request).await).await
    }
}

fn relative(url: &Value) -> &str {
    url["relativeUrl"].as_str().expect("an address")
}

#[tokio::test(flavor = "multi_thread")]
async fn a_page_has_a_new_revision_only_when_a_file_it_loads_changes() {
    let world = world();
    world.put("page.html", "<h1>one</h1>");
    world.put("style.css", "a{}");
    world.put("other.css", "b{}");
    let resource = json!({"_tag": "workspace-file", "threadId": "thread-1", "path": "page.html"});
    let first = world.url(resource.clone()).await.expect("an address");
    let page = world.get(relative(&first)).await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(page.text().starts_with("<h1>one</h1><script>"));
    assert_eq!(page.header("cache-control"), "private, no-cache");
    assert!(
        page.header("content-security-policy")
            .starts_with("sandbox")
    );
    let beside = |name: &str| relative(&first).replace("page.html", name);
    assert_eq!(world.get(&beside("style.css")).await.text(), "a{}");
    assert_eq!(
        world.get(&beside("later.css")).await.status,
        StatusCode::NOT_FOUND
    );

    let revision = |url: Value| url["fileRevision"].clone();
    let before = revision(world.url(resource.clone()).await.expect("an address"));
    assert!(before.is_string());
    world.put("other.css", "b{color:red}");
    assert_eq!(
        revision(world.url(resource.clone()).await.expect("an address")),
        before
    );
    world.put("style.css", "a{color:red}");
    let edited = revision(world.url(resource.clone()).await.expect("an address"));
    assert_ne!(edited, before);
    world.put("later.css", "c{}");
    assert_ne!(
        revision(world.url(resource).await.expect("an address")),
        edited
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn media_is_streamed_whole_and_in_ranges() {
    let world = world();
    let film: Vec<u8> = (0..400_000_u32).map(|n| (n % 251) as u8).collect();
    world.put("film.mp4", &film);
    let url = world
        .url(json!({"_tag": "media-file", "threadId": "thread-1", "path": "film.mp4"}))
        .await
        .expect("an address");
    let url = relative(&url);
    let whole = world.get(url).await;
    assert!(whole.body == film);
    assert_eq!(whole.header("cache-control"), "private, no-store");
    let part = world
        .request("GET", url, &[("range", "bytes=130000-270000")])
        .await;
    assert_eq!(part.status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(part.header("content-range"), "bytes 130000-270000/400000");
    assert!(part.body == film[130_000..=270_000]);
    let beyond = world
        .request("GET", url, &[("range", "bytes=400000-")])
        .await;
    assert_eq!(beyond.status, StatusCode::RANGE_NOT_SATISFIABLE);
    let head = world.request("HEAD", url, &[]).await;
    assert_eq!(
        (head.header("content-length"), head.body.len()),
        ("400000", 0)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_threads_own_folder_answers_for_relative_and_network_paths() {
    let world = world();
    for path in ["a.png", "//server/share/a.png"] {
        let error = world
            .url(json!({"_tag": "media-file", "threadId": "gone", "path": path}))
            .await
            .expect_err("no thread");
        assert_eq!(error["_tag"], "AssetWorkspaceContextNotFoundError");
        assert_eq!(error["resource"]["path"], path);
    }
    let error = world
        .url(json!({"_tag": "media-file", "threadId": "thread-1", "path": "//server/share/a.png"}))
        .await
        .expect_err("another computer");
    assert_eq!(error["_tag"], "AssetWorkspaceAssetNotFoundError");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_tools_image_needs_its_own_signed_address() {
    let world = world();
    let image = json!({"type": "image", "mimeType": "image/png", "data": "iVBORw0KGgo="});
    *world.host.output.lock().expect("lock") = Some(json!([image]));
    let resource = |index: u32| json!({"_tag": "tool-output-image", "threadId": "thread-1", "itemId": "item-1", "index": index});
    let url = world.url(resource(0)).await.expect("an address");
    let url = relative(&url);
    assert!(url.ends_with("/image-1.png"));
    let image = world.get(url).await;
    assert_eq!(
        (image.header("content-type"), image.body.as_slice()),
        ("image/png", b"\x89PNG\r\n\x1a\n".as_slice())
    );
    let again = world
        .request("GET", url, &[("if-none-match", image.header("etag"))])
        .await;
    assert_eq!(again.status, StatusCode::NOT_MODIFIED);
    let error = world.url(resource(1)).await.expect_err("one image");
    assert_eq!(error["_tag"], "AssetWorkspaceAssetNotFoundError");

    let at = "/api/assets/".len() + 10;
    let other = if &url[at..=at] == "A" { "B" } else { "A" };
    let forged = format!("{}{other}{}", &url[..at], &url[at + 1..]);
    assert_eq!(world.get(&forged).await.status, StatusCode::NOT_FOUND);
    let (_, upload) = world.upload_url("a.txt", "text/plain", 1).await;
    let token = upload.rsplit('/').next().expect("a token");
    let crossed = world.get(&format!("/api/assets/{token}/a.txt")).await;
    assert_eq!(crossed.status, StatusCode::NOT_FOUND);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_upload_is_stored_only_when_complete_and_is_taken_into_a_thread() {
    let world = world();
    let (id, url) = world.upload_url("notes.txt", "Text/Plain", 5).await;
    assert_eq!(
        world.upload(&url, b"hello!", 6).await.status,
        StatusCode::BAD_REQUEST
    );
    let short = world.upload(&url, b"hel", 5).await;
    assert_eq!(short.text(), "Body was 3 bytes, expected 5.");
    assert!(world.stored().is_empty());
    for _ in 0..2 {
        assert_eq!(
            world.upload(&url, b"hello", 5).await.status,
            StatusCode::NO_CONTENT
        );
    }
    assert_eq!(
        world.upload(&url, b"other", 5).await.status,
        StatusCode::CONFLICT
    );
    assert_eq!(world.stored().len(), 1);

    let thread = ThreadId::new("thread-1").expect("an id");
    let sent = |id: &str, size: usize| -> ChatAttachment {
        serde_json::from_value(json!({"type": "file", "id": id, "name": "notes.txt", "mimeType": "Text/Plain", "sizeBytes": size}))
            .expect("an attachment")
    };
    let (missing, _) = world.upload_url("b.txt", "text/plain", 5).await;
    let refused = world
        .assets
        .claim(&thread, vec![sent(&id, 5), sent(&missing, 5)])
        .await
        .expect_err("one was never sent");
    assert_eq!(
        refused.to_string(),
        "Attachment 'notes.txt' cannot be sent: attachment not found (removed or expired)."
    );
    assert_eq!(world.stored().len(), 1, "the first copy is taken back");

    let claimed = world
        .assets
        .claim(&thread, vec![sent(&id, 5)])
        .await
        .expect("claimed");
    let ChatAttachment::File(file) = &claimed.attachments[0] else {
        panic!("a file");
    };
    assert!(file.id.starts_with("thread-1-") && file.mime_type == "text/plain");
    world
        .assets
        .delete_attachment(serde_json::from_value(json!({"attachmentId": file.id})).expect("input"))
        .await;
    world
        .assets
        .delete_attachment(serde_json::from_value(json!({"attachmentId": id})).expect("input"))
        .await;
    let kept = world.assets.attachment_path(&file.id).expect("still there");
    assert_eq!(fs::read(kept).expect("the file"), b"hello");
    assert_eq!(world.stored().len(), 1);
    world
        .assets
        .remove_attachments(vec![file.id.clone(), "../../secret".to_owned()])
        .await
        .expect("removed");
    assert!(world.stored().is_empty());
}

#[tokio::test]
async fn a_claimed_document_has_its_text_beside_it() {
    let world = world();
    let document = include_bytes!("../../vanish-office/tests/hello.docx");
    let (id, url) = world
        .upload_url("plan.docx", "application/octet-stream", document.len())
        .await;
    world.upload(&url, document, document.len()).await;
    let sent = json!({"type": "file", "id": id, "name": "plan.docx", "mimeType": "application/octet-stream", "sizeBytes": document.len()});
    let claimed = world
        .assets
        .claim(
            &ThreadId::new("thread-1").expect("an id"),
            vec![serde_json::from_value(sent).expect("an attachment")],
        )
        .await
        .expect("claimed");
    let text = extracted_text_path(&claimed.paths[0]).expect("a document");
    assert_eq!(fs::read_to_string(text).expect("its text"), "Hello");
    world.assets.release(claimed.paths).await;
    assert_eq!(world.stored().len(), 1, "only the upload stays");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agents_page_keeps_its_sandbox_and_its_proof_to_itself() {
    let world = world();
    let id = "thread-1-00000000-0000-4000-8000-000000000000-html";
    fs::write(
        Path::new(&world.attachments).join(format!("{id}.html")),
        "<!doctype html><p>app</p>",
    )
    .expect("a page");
    let plain = world
        .url(json!({"_tag": "attachment", "attachmentId": id, "disposition": "inline"}))
        .await
        .expect("an address");
    let full = world
        .get(&format!("{}?vanish-fullscreen=1", relative(&plain)))
        .await;
    assert!(full.text().starts_with("<!doctype html><p>app</p><script>"));
    assert_eq!(full.header("content-length"), full.body.len().to_string());
    assert_eq!(full.header("etag"), "");
    assert!(
        full.header("content-security-policy")
            .starts_with("sandbox")
    );

    let app = world
        .url(
            json!({"_tag": "attachment", "attachmentId": id, "disposition": "inline",
            "renderIntent": "mcp-app", "mcpAppDocumentId": "11111111-1111-4111-8111-111111111111"}),
        )
        .await
        .expect("an address");
    let proof = app["mcpAppDocumentProof"].as_str().expect("a proof");
    let opened = world.get(relative(&app)).await;
    assert!(opened.text().contains(proof));
    assert!(
        opened
            .header("content-security-policy")
            .starts_with("sandbox")
    );
    assert_eq!(opened.header("cache-control"), "private, no-store");
    let fetched = world
        .request("GET", relative(&app), &[("origin", "null")])
        .await;
    assert_eq!(fetched.status, StatusCode::OK);
    assert!(!fetched.text().contains(proof));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pasted_image_must_match_what_it_says_and_keeps_its_id() {
    let world = world();
    let persist = async |mime_type: &str, size: usize| {
        let input = json!({"threadId": "thread-1", "messageId": "message-1", "attachments": [{
            "type": "image", "name": "a.png", "mimeType": mime_type, "sizeBytes": size,
            "dataUrl": "data:image/png;base64,AAAA",
        }]});
        world
            .assets
            .persist_chat_attachments(serde_json::from_value(input).expect("input"))
            .await
    };
    let first = persist("image/png", 3).await.expect("stored");
    assert_eq!(persist("image/png", 3).await.expect("stored"), first);
    assert_eq!(world.stored().len(), 1);
    let error = persist("image/png", 4).await.expect_err("the wrong size");
    assert_eq!(
        error.message,
        "Attachment a.png size does not match its payload."
    );
    let error = persist("image/gif", 3).await.expect_err("the wrong type");
    assert_eq!(
        error.message,
        "Attachment a.png has an invalid image payload."
    );
}
