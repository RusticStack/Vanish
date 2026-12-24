//! `vanish browser open`: what `BROWSER` names in the terminals of agents, so that a login or a
//! preview opens where its reader is.

#[cfg(target_os = "linux")]
use std::path::Path;
use std::time::Duration;

use vanish_contracts::{PreviewOpenInput, PreviewRuntime, ThreadId, methods as m};
use vanish_machine::Editors;

use super::args::{Args, BASE_DIR, Command, word};
use super::link::{self, Server};
use super::{Outcome, note};

const OPENS_WITHIN: Duration = Duration::from_secs(30);

pub(super) const COMMANDS: &[Command] = &[Command {
    name: "browser open",
    about: "Open a page: in the browser of the thread it is called from, else in this computer's",
    words: &[word("url", "The address")],
    options: &[BASE_DIR],
    run: |args| Box::pin(open(args)),
}];

/// The script that terminals of agents get as `BROWSER`. None where its path could not stand in
/// there: programs split the value at spaces.
#[cfg(target_os = "linux")]
pub(crate) fn script(
    program: &Path,
    base_dir: &Path,
    state_dir: &Path,
) -> std::io::Result<Option<String>> {
    use std::os::unix::fs::PermissionsExt as _;

    let script = state_dir.join("bin").join("vanish-browser");
    let splits = |c: char| c.is_whitespace() || "'\"\\`$".contains(c);
    let Some(name) = script.to_str().filter(|name| !name.contains(splits)) else {
        return Ok(None);
    };
    let text = format!(
        "#!/bin/sh\nexec {} browser open --base-dir {} \"$@\"\n",
        crate::cli::quoted(program),
        crate::cli::quoted(base_dir)
    );
    std::fs::create_dir_all(state_dir.join("bin"))?;
    std::fs::write(&script, text)?;
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))?;
    Ok(Some(name.to_owned()))
}

/// Whether the page is open in the browser of the thread this runs in.
async fn in_thread(args: &Args, url: &str) -> bool {
    let is_page = url::Url::parse(url).is_ok_and(|url| matches!(url.scheme(), "http" | "https"));
    let thread = std::env::var(vanish_terminal::env::THREAD_ENV).ok();
    let Some(thread_id) = thread
        .filter(|_| is_page)
        .and_then(|id| ThreadId::new(id).ok())
    else {
        return false;
    };
    let ask = async {
        let server = Server::running(&link::base_dir(args)?);
        let server = server.ok_or_else(|| super::Failure::new("No server runs."))?;
        let input = PreviewOpenInput {
            thread_id,
            url: Some(url.to_owned()),
            viewport: None,
            profile_id: None,
            runtime: Some(PreviewRuntime::Server),
            color_scheme: None,
            zoom_factor: None,
            reveal: Some(true),
        };
        server.rpc().await?.call::<m::PreviewOpen>(&input).await
    };
    matches!(tokio::time::timeout(OPENS_WITHIN, ask).await, Ok(Ok(_)))
}

/// Never fails: programs that open a page take a failure as the end of their login.
async fn open(args: &Args) -> Outcome {
    let url = args.word("url");
    note(if in_thread(args, url).await {
        format!("Opened in Vanish's browser. If the page does not load, use this address: {url}")
    } else if Editors::default().open_url(url).await.is_ok() {
        format!("Opened in this computer's browser. If no page opens, use this address: {url}")
    } else {
        format!("No browser could open the page. Use this address: {url}")
    });
    Ok(())
}
