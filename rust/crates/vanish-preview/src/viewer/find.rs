//! Finding a text on a page. The page's own engine marks the matches over its text, in a world the
//! page's scripts do not share.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use vanish_preview_wire::stream::{Found, FromServer};

use super::{Viewer, lock};
use crate::page::{Page, PageError, World};
use crate::tabs::Tab;
use crate::text::graphemes;

const FIND: &str = include_str!("find.js");
const SHOW: &str = include_str!("showFound.js");
const ELEMENT: &str = "() => globalThis.vanishFind?.element ?? null";
const QUERY_LIMIT: usize = 1000;
/// Matches that are counted and marked.
const MOST: u32 = 2000;
const MOST_FRAMES: usize = 50;
/// A frame that is busy, or not there yet, is left out.
const FRAME_TIMEOUT: Duration = Duration::from_secs(1);
const TIMEOUT: Duration = Duration::from_secs(5);

/// The matches of one frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
struct InFrame {
    count: u32,
    /// The one the viewer is at.
    now: Option<u32>,
    /// The first one that is not above what the frame shows.
    first: Option<u32>,
    more: bool,
}

/// A place in its element, for the browser to scroll to.
#[derive(Deserialize, Serialize)]
struct Place {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

/// Which match is next: the number of the frame and of the match in it.
fn next(frames: &[InFrame], step: i32) -> Option<(usize, u32)> {
    let total: u32 = frames.iter().map(|frame| frame.count).sum();
    let mut before = 0;
    let (mut now, mut first) = (None, None);
    for frame in frames {
        now = now.or(frame.now.map(|at| before + at));
        first = first.or(frame.first.map(|at| before + at));
        before += frame.count;
    }
    let first = i64::from(first.unwrap_or(0));
    let wanted = match now {
        Some(now) => i64::from(now) + i64::from(step),
        // The one before what is in sight.
        None if step < 0 => first - 1,
        None => first,
    };
    let mut wanted = u32::try_from(wanted.checked_rem_euclid(i64::from(total))?).ok()?;
    for (number, frame) in frames.iter().enumerate() {
        if wanted < frame.count {
            return Some((number, wanted));
        }
        wanted -= frame.count;
    }
    None
}

async fn search(page: &Page, query: &str, step: i32) -> Found {
    let mut found = Found {
        query: query.to_owned(),
        ..Found::default()
    };
    let mut worlds = Vec::new();
    let mut frames: Vec<InFrame> = Vec::new();
    for frame in page.frames().into_iter().take(MOST_FRAMES) {
        let asked = async {
            let world = page.world(frame, World::Own).await?;
            let left = MOST - found.count;
            let in_frame: InFrame = world.call(FIND, vec![query.into(), left.into()]).await?;
            Ok::<_, PageError>((world, in_frame))
        };
        match tokio::time::timeout(FRAME_TIMEOUT, asked).await {
            Ok(Ok((world, in_frame))) => {
                // Whatever the page made of our script, the sum stays in bounds.
                found.count = (found.count + in_frame.count).min(MOST);
                found.more |= in_frame.more;
                worlds.push(world);
                frames.push(in_frame);
            }
            // The frame is gone.
            Ok(Err(_)) => {}
            Err(_) => found.more = true,
        }
    }
    let Some((number, index)) = next(&frames, step) else {
        return found;
    };
    let before: u32 = frames[..number].iter().map(|frame| frame.count).sum();
    found.at = before + index + 1;
    let world = &worlds[number];
    let shown = async {
        for (at, left) in worlds.iter().enumerate() {
            if at != number && frames[at].now.is_some() {
                left.call::<Option<Place>>(SHOW, vec![Value::Null.into()])
                    .await?;
            }
        }
        if let Some(place) = world
            .call::<Option<Place>>(SHOW, vec![index.into()])
            .await?
            && let Some(element) = world.call_handle(ELEMENT, vec![]).await?
        {
            element.scroll_to(&place).await?;
        }
        Ok::<_, PageError>(())
    };
    // The match is marked, wherever the page is.
    let _ = tokio::time::timeout(FRAME_TIMEOUT, shown).await;
    found
}

impl Viewer {
    pub(super) async fn find(&self, tab: &Tab, query: &str, step: i32) {
        // A question of the page keeps it from running anything.
        if tab.state().dialog.is_some() {
            return;
        }
        let query = graphemes(query, QUERY_LIMIT);
        lock(&self.hands).finding = !query.is_empty();
        let found = tokio::time::timeout(TIMEOUT, search(&tab.page, query, step)).await;
        self.push(FromServer::Found(found.unwrap_or_else(|_| Found {
            query: query.to_owned(),
            ..Found::default()
        })));
    }

    /// Takes the marks of a search off the page.
    pub(super) async fn end_find(&self, tab: &Tab) {
        if lock(&self.hands).finding {
            self.find(tab, "", 0).await;
        }
    }

    /// The matches went with their document.
    pub(crate) fn forget_find(&self) {
        if std::mem::take(&mut lock(&self.hands).finding) {
            self.push(FromServer::Found(Found::default()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_search_goes_through_all_frames_and_starts_over() {
        let frame = |count, now, first| InFrame {
            count,
            now,
            first,
            more: false,
        };
        let fresh = [
            frame(3, None, Some(2)),
            frame(0, None, None),
            frame(2, None, Some(0)),
        ];
        assert_eq!(next(&fresh, 0), Some((0, 2)));
        assert_eq!(next(&fresh, 1), Some((0, 2)));
        assert_eq!(next(&fresh, -1), Some((0, 1)));
        let at_last = [frame(3, None, None), frame(2, Some(1), Some(0))];
        assert_eq!(next(&at_last, 0), Some((1, 1)));
        assert_eq!(next(&at_last, 1), Some((0, 0)));
        assert_eq!(next(&at_last, -1), Some((1, 0)));
        // All above what is in sight: from the top.
        assert_eq!(next(&[frame(2, None, None)], 0), Some((0, 0)));
        assert_eq!(next(&[frame(0, None, None)], 1), None);
        assert_eq!(next(&[], 0), None);
    }
}
