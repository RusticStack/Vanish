//! Dropdowns. Chromium draws a select's options outside the page, where the pictures never show
//! them, so a press must not open them: the viewer draws them instead.

use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use vanish_preview_wire::stream::{FromServer, SelectMenu};

use super::{Viewer, lock};
use crate::cdp::Ignored;
use crate::page::{Argument, Handle, MAIN, Page, World};

const GUARD: &str = include_str!("guardSelectAtPoint.js");
const OFFER: &str = include_str!("offerSelectMenu.js");
const CHOOSE: &str = include_str!("chooseSelectOption.js");
const OPTION_LIMIT: u32 = 10_000;
const LABEL_LIMIT: u32 = 150;
/// A page that is busy opens its options itself.
const GUARD_TIMEOUT: Duration = Duration::from_secs(1);

/// A select that was pressed. It lives in the page's own world, whose events it must stop.
pub(super) type Press = Arc<Handle>;

pub(super) struct Menu {
    pub(super) id: String,
    select: Press,
}

pub(super) async fn guard(page: &Page, x: f64, y: f64) -> Option<Press> {
    let guarded = async {
        let world = page.world(MAIN, World::Main).await?;
        world
            .call_handle(
                GUARD,
                vec![x.into(), y.into(), Argument::from(OPTION_LIMIT)],
            )
            .await
    };
    let guarded = tokio::time::timeout(GUARD_TIMEOUT, guarded).await;
    guarded.ok()?.ok()?.map(Arc::new)
}

/// Runs a function on an object of the page. Nothing when the page is gone, or the object with its
/// document. `waits` for a promise, which in the page's own world may be one that never ends.
pub(super) async fn call<T: serde::de::DeserializeOwned + Send + 'static>(
    page: &Page,
    press: &Press,
    function: &str,
    arguments: Value,
    waits: bool,
) -> Option<T> {
    #[derive(serde::Deserialize)]
    struct Answer<T> {
        result: Remote<T>,
    }
    #[derive(serde::Deserialize)]
    struct Remote<T> {
        value: Option<T>,
    }
    let answer = page.session().call::<Answer<T>>(
        "Runtime.callFunctionOn",
        json!({
            "objectId": press.id(),
            "functionDeclaration": function,
            "arguments": arguments,
            "returnByValue": true,
            "awaitPromise": waits,
            "userGesture": true,
        }),
    );
    answer.await.ok()?.result.value
}

/// The press is over: the page's own handling of it goes on.
pub(super) async fn stop(page: &Page, press: &Press) {
    let stopped = page.session().call::<Ignored>(
        "Runtime.callFunctionOn",
        json!({
            "objectId": press.id(),
            "functionDeclaration": "function () { this.stop(); }",
        }),
    );
    let _ = stopped.await;
}

impl Viewer {
    /// Offers the options after the release, so that those a page adds on a press or a click count.
    pub(super) async fn offer_menu(&self, page: &Page, press: Press) {
        let limits = json!([{ "value": LABEL_LIMIT }, { "value": OPTION_LIMIT }]);
        let offered = call::<Option<SelectMenu>>(page, &press, OFFER, limits, false).await;
        let Some(Some(mut menu)) = offered else {
            return;
        };
        menu.id = uuid::Uuid::new_v4().to_string();
        lock(&self.hands).menu = Some(Menu {
            id: menu.id.clone(),
            select: press,
        });
        self.push(FromServer::SelectMenu(menu));
    }

    pub(crate) fn withdraw_menu(&self) {
        let menu = lock(&self.hands).menu.take();
        if let Some(menu) = menu {
            self.push(FromServer::SelectMenuClosed { id: menu.id });
        }
    }

    pub(super) async fn choose_option(&self, page: &Page, id: &str, index: i64) {
        let menu = lock(&self.hands).menu.take_if(|menu| menu.id == id);
        if let Some(menu) = menu {
            let arguments = json!([{ "value": index }]);
            call::<Value>(page, &menu.select, CHOOSE, arguments, false).await;
        }
    }
}
