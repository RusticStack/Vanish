//! Signed URLs, with the cases of `AssetAccess.test.ts`, and the answers they serve.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::io::Read;
use std::sync::Arc;

use common::*;
use vanish_workspace::assets::{AssetError, Assets, IssueContext, IssuedUrl, Resource};
use vanish_workspace::attachments::{AttachmentType, Attachments, ClaimError, upload_claims};
use vanish_workspace::favicon::Favicons;
use vanish_workspace::paths::ServerPaths;
use vanish_workspace::serve::{Body, Request, Response, content_disposition, respond};
use vanish_workspace::signer::Signer;

const NOW: u64 = 1_700_000_000_000;

struct World {
    home: Temp,
    project: Temp,
    assets: Assets,
    attachments: Arc<Attachments>,
    signer: Signer,
}

fn world() -> World {
    let home = temp();
    let project = temp();
    let server = ServerPaths {
        home: home.path.clone(),
        state_dir: mkdir(&home.path, "state"),
        secrets_dir: mkdir(&home.path, "state/secrets"),
    };
    let signer = Signer::new(&[7; 32]);
    let attachments = Arc::new(Attachments::new(&mkdir(&home.path, "state/attachments")).unwrap());
    let assets = Assets::new(
        signer.clone(),
        server,
        attachments.clone(),
        Arc::new(Favicons::new(home.path.clone())),
    );
    World {
        home,
        project,
        assets,
        attachments,
        signer,
    }
}

impl World {
    fn issue(&self, resource: &Resource) -> Result<IssuedUrl, AssetError> {
        let context = IssueContext {
            workspace_root: Some(self.project.path.clone()),
            ..IssueContext::default()
        };
        self.assets.issue(resource, &context, NOW)
    }

    fn media(&self, path: &str, download: bool) -> Result<IssuedUrl, AssetError> {
        self.issue(&Resource::MediaFile {
            path: path.to_owned(),
            download,
        })
    }

    fn workspace(&self, path: &str) -> Result<IssuedUrl, AssetError> {
        self.issue(&Resource::WorkspaceFile {
            path: path.to_owned(),
        })
    }

    fn draft(&self, path: &str, download: bool) -> Result<IssuedUrl, AssetError> {
        self.issue(&Resource::DraftWorkspaceFile {
            cwd: self.project.path.clone(),
            path: path.to_owned(),
            download,
        })
    }

    fn get(&self, url: &IssuedUrl, name: Option<&str>, request: Request<'_>) -> Option<Response> {
        let (token, named) = url
            .relative_url
            .strip_prefix("/api/assets/")?
            .split_once('/')?;
        let asset = self.assets.resolve(token, name.unwrap_or(named), NOW + 1)?;
        Some(respond(asset, request, b"<script></script>").unwrap())
    }

    fn body(&self, url: &IssuedUrl, name: Option<&str>) -> Option<Vec<u8>> {
        Some(read(self.get(url, name, Request::default())?))
    }
}

fn read(response: Response) -> Vec<u8> {
    match response.body {
        Body::Empty => Vec::new(),
        Body::Bytes(bytes) => bytes,
        Body::File(mut file) => {
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes).unwrap();
            bytes
        }
    }
}

#[test]
fn tokens_are_signed_and_expire() {
    let w = world();
    put(&w.project.path, "a.png", "png");
    let url = w.media("a.png", false).unwrap();
    assert_eq!(url.expires_at, NOW + 3_600_000);
    let (token, name) = url.relative_url["/api/assets/".len()..]
        .split_once('/')
        .unwrap();
    assert!(w.assets.resolve(token, name, url.expires_at).is_none());
    assert!(w.assets.resolve(token, "b.png", NOW).is_none());
    for bad in [
        format!("{token}x"),
        format!("x{token}"),
        token.replace('.', ""),
    ] {
        assert!(w.assets.resolve(&bad, name, NOW).is_none(), "{bad}");
    }
}

#[test]
fn media_outside_the_workspace_is_that_file_only() {
    let w = world();
    let other = temp();
    let shot = put(&other.path, "shot one.png", "png");
    put(&other.path, "sibling.png", "no");
    let url = w.media(&shot, false).unwrap();
    assert!(
        url.relative_url.ends_with("/shot%20one.png"),
        "{}",
        url.relative_url
    );
    assert_eq!(w.body(&url, None).unwrap(), b"png");
    assert!(w.body(&url, Some("sibling.png")).is_none());
    assert!(w.body(&url, Some("..%2Fsibling.png")).is_none());
}

#[test]
fn downloads_take_any_linked_file_and_check_it_is_the_same_one() {
    let w = world();
    let path = put(&w.project.path, "data.bin", "one");
    let url = w.media("data.bin", true).unwrap();
    let response = w.get(&url, None, Request::default()).unwrap();
    assert_eq!(
        response.header("Content-Type"),
        Some("application/octet-stream")
    );
    assert_eq!(
        response.header("Content-Disposition"),
        Some("attachment; filename=\"data.bin\"")
    );
    assert_eq!(
        response.header("Content-Security-Policy"),
        Some("default-src 'none'; sandbox")
    );
    // A replaced file needs a new URL.
    let next = put(&w.project.path, "next", "two");
    std::fs::rename(&next, &path).unwrap();
    assert!(w.body(&url, None).is_none());
    assert!(matches!(
        w.media("data.bin", false),
        Err(AssetError::MediaPreviewType)
    ));
}

#[test]
fn media_revisions_follow_the_file() {
    let w = world();
    put(&w.project.path, "a.png", "one");
    let first = w.media("a.png", false).unwrap().file_revision.unwrap();
    assert_eq!(
        w.media("a.png", false).unwrap().file_revision.unwrap(),
        first
    );
    put(&w.project.path, "a.png", "three");
    assert_ne!(
        w.media("a.png", false).unwrap().file_revision.unwrap(),
        first
    );
}

#[test]
fn refuses_what_it_cannot_preview() {
    let w = world();
    put(&w.project.path, "notes.txt", "x");
    mkdir(&w.project.path, "folder.png");
    assert!(matches!(
        w.media("notes.txt", false),
        Err(AssetError::MediaPreviewType)
    ));
    assert!(matches!(
        w.media("folder.png", false),
        Err(AssetError::MediaNotFound { .. })
    ));
    assert!(matches!(
        w.media("gone.png", false),
        Err(AssetError::MediaNotFound { .. })
    ));
    assert!(matches!(
        w.workspace("notes.txt"),
        Err(AssetError::WorkspacePreviewType)
    ));
    assert!(matches!(
        w.workspace("gone.html"),
        Err(AssetError::NotFound { .. })
    ));
    assert!(matches!(
        w.workspace("../a.html"),
        Err(AssetError::PathValidation)
    ));
    // A link whose target is not previewable does not become so by its name.
    let other = temp();
    let secret = put(&other.path, "key.pem", "x");
    if link_file(&secret, &at(&w.project.path, "disguised.png")) {
        assert!(w.media("disguised.png", false).is_err());
        assert!(w.workspace("disguised.png").is_err());
    }
}

#[test]
fn server_state_gets_no_url() {
    let w = world();
    let secret = put(&w.home.path, "state/secrets/a.png", "x");
    let database = put(&w.home.path, "state/statev2.sqlite", "x");
    assert!(w.media(&secret, false).is_err());
    assert!(w.media(&secret, true).is_err());
    assert!(w.media(&database, true).is_err());
    link_dir(
        &at(&w.home.path, "state/secrets"),
        &at(&w.project.path, "peek"),
    );
    assert!(w.media("peek/a.png", false).is_err());
    assert!(w.workspace("peek/a.png").is_err());
    assert!(w.draft("peek/a.png", true).is_err());
}

#[test]
fn network_media_outside_the_project_is_not_touched() {
    let w = world();
    let started = std::time::Instant::now();
    for path in ["//attacker.test/s/a.png", r"\\attacker.test\s\a.png"] {
        assert!(
            matches!(w.media(path, false), Err(AssetError::MediaNotFound { .. })),
            "{path}"
        );
        assert!(w.draft(path, false).is_err(), "{path}");
    }
    assert!(started.elapsed() < std::time::Duration::from_millis(500));
}

#[test]
fn draft_media_resolves_from_the_draft_folder_and_home() {
    let w = world();
    put(&w.project.path, "clip.mp4", "video");
    put(&w.project.path, "sound.mp3", "audio");
    put(&w.home.path, "pictures/me.png", "home");
    for name in ["clip.mp4", "sound.mp3"] {
        assert!(w.draft(name, false).is_ok(), "{name}");
    }
    let url = w.draft("~/pictures/me.png", false).unwrap();
    assert_eq!(w.body(&url, None).unwrap(), b"home");
    for escape in ["../x.mp4", "a/../../x.mp4"] {
        assert!(w.draft(escape, false).is_err(), "{escape}");
    }
}

#[test]
fn a_folder_linked_from_outside_grants_only_its_target() {
    let w = world();
    let other = temp();
    put(&other.path, "site/page.html", "<img src=a.png>");
    put(&other.path, "site/a.png", "png");
    link_dir(&at(&other.path, "site"), &at(&w.project.path, "linked"));
    let url = w.workspace("linked/page.html").unwrap();
    assert!(w.body(&url, None).is_some());
    assert!(w.body(&url, Some("a.png")).is_none());
}

#[test]
fn a_page_serves_its_dependencies_and_nothing_above_or_hidden() {
    let w = world();
    let p = &w.project.path;
    put(p, "site/page.html", "<p>");
    put(p, "site/css/a.css", "body{}");
    put(p, "site/.env.js", "x");
    put(p, "site/notes.txt", "x");
    put(p, "above.js", "x");
    let url = w.workspace("site/page.html").unwrap();
    let page = w.get(&url, None, Request::default()).unwrap();
    assert_eq!(
        page.header("Content-Type"),
        Some("text/html; charset=utf-8")
    );
    assert_eq!(
        page.header("Content-Security-Policy"),
        Some("sandbox allow-scripts allow-forms allow-popups allow-downloads")
    );
    assert_eq!(page.header("Cache-Control"), Some("private, no-cache"));
    assert_eq!(read(page), b"<p><script></script>");
    let css = w.get(&url, Some("css/a.css"), Request::default()).unwrap();
    assert_eq!(css.header("Content-Type"), Some("text/css"));
    let etag = css.header("ETag").unwrap().to_owned();
    let again = Request {
        if_none_match: Some(&etag),
        ..Request::default()
    };
    assert_eq!(w.get(&url, Some("css/a.css"), again).unwrap().status, 304);
    for refused in [
        ".env.js",
        "notes.txt",
        "../above.js",
        "..%2Fabove.js",
        "%2e%2e/above.js",
    ] {
        assert!(w.body(&url, Some(refused)).is_none(), "{refused}");
    }
    // The page may be edited under the same URL; a swap for a link may not.
    put(p, "site/page.html", "<b>");
    assert_eq!(w.body(&url, None).unwrap(), b"<b><script></script>");
    let other = temp();
    put(&other.path, "css/a.css", "stolen");
    std::fs::remove_dir_all(at(p, "site/css")).unwrap();
    link_dir(&at(&other.path, "css"), &at(p, "site/css"));
    assert!(w.body(&url, Some("css/a.css")).is_none());
}

#[test]
fn a_url_stays_on_the_file_it_named() {
    let w = world();
    let p = &w.project.path;
    put(p, "art/logo.svg", "<svg/>");
    let url = w.workspace("art/logo.svg").unwrap();
    let other = temp();
    put(&other.path, "art/logo.svg", "<stolen/>");
    std::fs::remove_dir_all(at(p, "art")).unwrap();
    link_dir(&at(&other.path, "art"), &at(p, "art"));
    assert!(w.body(&url, None).is_none());
}

#[test]
fn ranges_and_validators() {
    let w = world();
    put(&w.project.path, "a.png", "0123456789");
    let url = w.media("a.png", false).unwrap();
    let range = |header: &'static str| Request {
        range: Some(header),
        ..Request::default()
    };
    let part = w.get(&url, None, range("bytes=2-4")).unwrap();
    assert_eq!(
        (part.status, part.header("Content-Range")),
        (206, Some("bytes 2-4/10"))
    );
    assert_eq!(read(part), b"234");
    assert_eq!(read(w.get(&url, None, range("bytes=-3")).unwrap()), b"789");
    let beyond = w.get(&url, None, range("bytes=10-")).unwrap();
    assert_eq!(
        (beyond.status, beyond.header("Content-Range")),
        (416, Some("bytes */10"))
    );
    assert_eq!(w.get(&url, None, range("bytes=4-2")).unwrap().status, 200);
    let conditional = Request {
        if_range: true,
        ..range("bytes=2-4")
    };
    assert_eq!(w.get(&url, None, conditional).unwrap().status, 200);
    let head = Request {
        head: true,
        ..Request::default()
    };
    let head = w.get(&url, None, head).unwrap();
    assert_eq!(head.header("Content-Length"), Some("10"));
    assert!(read(head).is_empty());
}

#[test]
fn download_names_are_safe_in_a_header() {
    assert_eq!(content_disposition(None), "attachment");
    assert_eq!(
        content_disposition(Some("a \"b\"\r\n.txt")),
        "attachment; filename=\"a _b___.txt\""
    );
    assert_eq!(
        content_disposition(Some("é%20(1).txt")),
        "attachment; filename=\"__20(1).txt\"; filename*=UTF-8''%C3%A9%2520%281%29.txt"
    );
}

#[test]
fn uploads_claims_and_attachment_urls() {
    let w = world();
    let issue = |kind, name: &str, mime: &str, size| {
        w.attachments
            .issue_upload_url(&w.signer, kind, name, mime, size, NOW)
            .unwrap()
    };
    let upload = issue(AttachmentType::File, "page", "image/svg+xml", 6);
    assert!(upload.attachment_id.starts_with("pending-") && upload.attachment_id.ends_with("-svg"));
    let token = upload.relative_url.rsplit('/').next().unwrap();
    assert!(upload_claims(&w.signer, token, upload.expires_at).is_none());
    let claims = upload_claims(&w.signer, token, NOW).unwrap();
    let store = |body: &[u8]| w.attachments.store(&claims, &mut { body });
    assert_eq!(store(b"<svg/>!").unwrap_err().status, 400);
    assert_eq!(
        store(b"<sv").unwrap_err().detail,
        "Body was 3 bytes, expected 6."
    );
    store(b"<svg/>").unwrap();
    store(b"<svg/>").unwrap();
    assert_eq!(store(b"<gvs/>").unwrap_err().status, 409);
    let stored = w.attachments.find(&upload.attachment_id).unwrap();
    assert_eq!(
        std::fs::read_dir(at(&w.home.path, "state/attachments"))
            .unwrap()
            .count(),
        1
    );

    assert_eq!(
        w.attachments
            .plan_claim("Thread 1", "nonsense")
            .unwrap_err(),
        ClaimError::InvalidAttachmentId
    );
    assert_eq!(
        w.attachments
            .plan_claim("!!", &upload.attachment_id)
            .unwrap_err(),
        ClaimError::InvalidThreadId
    );
    let claim = w
        .attachments
        .plan_claim("Thread 1", &upload.attachment_id)
        .unwrap();
    assert!(claim.id.starts_with("thread-1-") && claim.final_path.ends_with(".svg"));
    assert_eq!(claim.current_path, stored);
    std::fs::rename(&claim.current_path, &claim.final_path).unwrap();
    assert_eq!(
        w.attachments.plan_claim("Thread 1", &claim.id).unwrap_err(),
        ClaimError::NotPending
    );
    assert_eq!(
        w.attachments
            .plan_claim("t", &upload.attachment_id)
            .unwrap_err(),
        ClaimError::NotFound
    );

    let url = w
        .issue(&Resource::Attachment {
            attachment_id: claim.id.clone(),
            inline: true,
            file_name: Some("drawing.svg".to_owned()),
            mime_type: None,
            mcp_app: false,
            mcp_app_document_id: None,
        })
        .unwrap();
    let response = w.get(&url, None, Request::default()).unwrap();
    assert_eq!(response.header("Content-Type"), Some("image/svg+xml"));
    assert_eq!(
        response.header("Content-Security-Policy"),
        Some("default-src 'none'; style-src 'unsafe-inline'; sandbox")
    );
    assert_eq!(read(response), b"<svg/>");
    for id in ["../x", "a/b", "thread-1-..", "C:x", ""] {
        assert!(w.attachments.find(id).is_none(), "{id}");
        assert!(w.attachments.path_of("..").is_none());
    }
    assert!(w.attachments.path_of("../secrets").is_none());
    // Only abandoned uploads are swept.
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(25 * 3600);
    let pending = issue(AttachmentType::Image, "a.png", "image/png", 1);
    let token = pending.relative_url.rsplit('/').next().unwrap();
    let claims = upload_claims(&w.signer, token, NOW).unwrap();
    w.attachments.store(&claims, &mut &b"p"[..]).unwrap();
    assert_eq!(w.attachments.sweep(std::time::SystemTime::now()), 0);
    assert_eq!(w.attachments.sweep(later), 1);
    assert!(w.attachments.find(&claim.id).is_some());
}

#[test]
fn project_favicons_get_a_url_named_by_their_bytes() {
    let w = world();
    let resource = Resource::ProjectFavicon {
        cwd: w.project.path.clone(),
    };
    let missing = w.issue(&resource).unwrap();
    assert!(missing.relative_url.ends_with("/project-favicon-missing"));
    assert!(w.body(&missing, None).is_none());
    let other = world();
    put(&other.project.path, "favicon.svg", "<svg/>");
    let resource = Resource::ProjectFavicon {
        cwd: other.project.path.clone(),
    };
    let found = other.issue(&resource).unwrap();
    assert_eq!(found.source_path.as_deref(), Some("favicon.svg"));
    assert!(
        found.relative_url.ends_with("-favicon.svg"),
        "{}",
        found.relative_url
    );
    assert_eq!(other.body(&found, None).unwrap(), b"<svg/>");
}
