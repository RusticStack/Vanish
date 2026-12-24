//! What a right click is about. A headless browser shows no menu, so the viewer shows one, unless
//! the page keeps the click for itself.

use std::sync::Arc;
use std::time::Duration;

use serde_json::json;
use vanish_preview_wire::stream::{FromServer, Place};

use super::Viewer;
use super::select::{Press, call};
use crate::page::{MAIN, Page, World};

const LOOK: &str = include_str!("placeAtPoint.js");
const TELL: &str = include_str!("tellPlace.js");
const ADDRESS_LIMIT: u32 = 8_192;
/// A page that is busy gets no menu.
const WAIT: Duration = Duration::from_secs(1);

/// Before the button goes down: from here on it is heard whether the page keeps the click.
pub(super) async fn look(page: &Page, x: f64, y: f64) -> Option<Press> {
    let looked = async {
        let world = page.world(MAIN, World::Own).await?;
        world.call_handle(LOOK, vec![x.into(), y.into()]).await
    };
    let looked = tokio::time::timeout(WAIT, looked).await;
    looked.ok()?.ok()?.map(Arc::new)
}

impl Viewer {
    /// After the button went up.
    pub(super) async fn tell_place(&self, page: &Page, place: Press, x: f64, y: f64) {
        let limits = json!([{ "value": ADDRESS_LIMIT }]);
        let told = call::<Option<Place>>(page, &place, TELL, limits, false);
        if let Ok(Some(Some(place))) = tokio::time::timeout(WAIT, told).await {
            self.push(FromServer::Place(Place { x, y, ..place }));
        }
    }
}
