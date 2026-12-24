//! Finds elements by Playwright's selectors, across frames.

use serde::Deserialize;
use serde_json::Value;

use super::bridge::{Bridge, Element};
use super::model::{FrameKey, MAIN, World};
use super::{Page, PageError, Progress};

/// A selector, taken apart where it enters a frame.
#[derive(Debug, Clone)]
pub struct Selector {
    /// How error messages name it.
    pub(crate) locator: String,
    chunks: Vec<Chunk>,
}

#[derive(Debug, Clone, Deserialize)]
struct Chunk {
    parsed: Value,
    /// Needs the page's own globals, as the React and Vue engines do.
    main: bool,
    text: String,
    /// The body of an `aria-ref`.
    #[serde(rename = "ref")]
    reference: Option<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Parsed {
    Failed { error: String },
    Read { locator: String, chunks: Vec<Chunk> },
}

/// Where the last part of a selector is looked for.
pub(crate) struct Place {
    pub(crate) bridge: Bridge,
    pub(crate) parsed: Value,
    pub(crate) frame_visible: bool,
}

/// An element that was found, and whether the frames around it are visible.
pub(crate) struct Found {
    pub(crate) element: Element,
    pub(crate) frame_visible: bool,
}

#[derive(Deserialize)]
struct Token {
    token: u64,
    #[serde(default)]
    log: String,
    #[serde(default)]
    visible: bool,
}

/// The frame number in a reference such as `f3e12`.
fn referenced_frame(reference: &str) -> Option<u32> {
    let (frame, element) = reference.strip_prefix('f')?.split_once('e')?;
    let digits = |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    (digits(frame) && digits(element))
        .then(|| frame.parse().ok())
        .flatten()
}

impl Page {
    /// # Errors
    /// When the selector is wrong or the page cannot read it.
    pub async fn selector(&self, text: &str) -> Result<Selector, PageError> {
        let bridge = self.main_bridge().await?;
        match bridge.value("parse", vec![text.into()]).await? {
            Parsed::Failed { error } => Err(PageError::Selector(error)),
            Parsed::Read { locator, chunks } => Ok(Selector { locator, chunks }),
        }
    }

    fn jump(&self, chunk: &Chunk, frame: FrameKey) -> Result<FrameKey, PageError> {
        let Some(seq) = chunk.reference.as_deref().and_then(referenced_frame) else {
            return Ok(frame);
        };
        self.model()
            .frames
            .iter()
            .find(|(_, frame)| frame.seq == seq)
            .map(|(key, _)| *key)
            .ok_or_else(|| {
                PageError::Selector(format!(
                    "Invalid frame in aria-ref selector \"{}\"",
                    chunk.text
                ))
            })
    }

    async fn bridge_for(&self, chunk: &Chunk, frame: FrameKey) -> Result<Bridge, PageError> {
        let world = if chunk.main { World::Main } else { World::Own };
        self.world(frame, world).await?.bridge().await
    }

    /// Goes through the frames a selector names. Nothing when one of them is not there.
    pub(crate) async fn place(
        &self,
        start: FrameKey,
        selector: &Selector,
        strict: bool,
    ) -> Result<Option<Place>, PageError> {
        let Some((last, frames)) = selector.chunks.split_last() else {
            return Ok(None);
        };
        let mut frame = start;
        let mut frame_visible = true;
        for chunk in frames {
            frame = self.jump(chunk, frame)?;
            let bridge = self.bridge_for(chunk, frame).await?;
            let found: Option<Token> = bridge
                .value(
                    "frames",
                    vec![
                        chunk.parsed.clone().into(),
                        strict.into(),
                        chunk.text.as_str().into(),
                    ],
                )
                .await?;
            let Some(found) = found else { return Ok(None) };
            let Some(element) = bridge.element("take", vec![found.token.into()]).await? else {
                return Ok(None);
            };
            let Some(inside) = self.content_frame(&element).await? else {
                return Ok(None);
            };
            frame = inside;
            frame_visible = frame_visible && found.visible;
        }
        frame = self.jump(last, frame)?;
        Ok(Some(Place {
            bridge: self.bridge_for(last, frame).await?,
            parsed: last.parsed.clone(),
            frame_visible,
        }))
    }

    /// The first match now, or nothing.
    pub(crate) async fn find(
        &self,
        selector: &Selector,
        mark: bool,
        log: &Progress,
    ) -> Result<Option<Found>, PageError> {
        let Some(place) = self.place(MAIN, selector, true).await? else {
            return Ok(None);
        };
        let found: Option<Token> = place
            .bridge
            .value(
                "find",
                vec![place.parsed.into(), true.into(), mark.into()],
            )
            .await?;
        let Some(found) = found else { return Ok(None) };
        log.log(found.log);
        let element = place
            .bridge
            .element("take", vec![found.token.into()])
            .await?;
        Ok(element.map(|element| Found {
            element,
            frame_visible: place.frame_visible,
        }))
    }

    /// How many elements match now.
    ///
    /// # Errors
    /// When the selector is wrong or the page is gone.
    pub async fn count(&self, selector: &Selector) -> Result<u32, PageError> {
        let counted = async {
            let Some(place) = self.place(MAIN, selector, false).await? else {
                return Ok(0);
            };
            place.bridge.value("count", vec![place.parsed.into()]).await
        };
        match counted.await {
            Err(error) if error.may_retry() => Ok(0),
            counted => counted,
        }
    }

    /// Waits for the selector to match one element, visible or not.
    ///
    /// # Errors
    /// When it matches several, or none in time.
    pub async fn attached(
        &self,
        selector: &Selector,
        progress: &Progress,
    ) -> Result<Element, PageError> {
        progress.log(format!("waiting for {}", selector.locator));
        let mut pauses = Pauses::new(progress);
        loop {
            match self.find(selector, false, progress).await {
                Ok(Some(found)) => return Ok(found.element),
                Err(error) if !error.may_retry() => return Err(error),
                Ok(None) | Err(_) => pauses.next().await,
            }
        }
    }

    /// The frame an element shows, if it is one.
    pub(crate) async fn content_frame(
        &self,
        element: &Element,
    ) -> Result<Option<FrameKey>, PageError> {
        Ok(self
            .node_frame(element)
            .await?
            .and_then(|id| self.model().frame_of(&id)))
    }

    async fn node_frame(&self, element: &Element) -> Result<Option<String>, PageError> {
        #[derive(Deserialize)]
        struct Described {
            node: Node,
        }
        #[derive(Deserialize)]
        struct Node {
            #[serde(rename = "frameId")]
            frame_id: Option<String>,
        }
        let described: Described = element
            .session()
            .call(
                "DOM.describeNode",
                serde_json::json!({ "objectId": element.object() }),
            )
            .await?;
        Ok(described.node.frame_id)
    }

    /// The element of the parent's document that shows the frame.
    pub(crate) async fn frame_element(&self, frame: FrameKey) -> Result<Element, PageError> {
        #[derive(Deserialize)]
        struct Owner {
            #[serde(rename = "backendNodeId")]
            backend_node_id: i64,
        }
        let detached = || PageError::Other("Frame has been detached.".to_owned());
        let (id, parent) = {
            let model = self.model();
            let frame = model.frames.get(&frame).ok_or_else(detached)?;
            (frame.id.clone(), frame.parent.ok_or_else(detached)?)
        };
        let bridge = self.bridge(parent).await?;
        let owner: Owner = bridge
            .context
            .session
            .call("DOM.getFrameOwner", serde_json::json!({ "frameId": &*id }))
            .await?;
        bridge.resolve(owner.backend_node_id).await
    }
}

/// The growing pauses between Playwright's tries.
pub(crate) struct Pauses {
    steps: Vec<u64>,
    next: usize,
}

impl Pauses {
    pub(crate) fn new(progress: &Progress) -> Self {
        let mut steps = vec![0, 20, 50, 100, 100, 500];
        let most = progress.timeout().as_millis() / 5;
        while steps.len() > 1 && steps.last().is_some_and(|step| u128::from(*step) > most) {
            steps.pop();
        }
        Self::of(steps)
    }

    /// These pauses, the last one again and again.
    pub(crate) fn of(steps: Vec<u64>) -> Self {
        Self { steps, next: 1 }
    }

    pub(crate) async fn next(&mut self) {
        let at = self.next.min(self.steps.len().saturating_sub(1));
        self.next += 1;
        let pause = self.steps.get(at).copied().unwrap_or_default();
        // Even without a pause the deadline must get its turn.
        tokio::time::sleep(std::time::Duration::from_millis(pause.max(1))).await;
    }
}

#[cfg(test)]
mod tests {
    use super::referenced_frame;

    #[test]
    fn frame_numbers_are_read_from_references() {
        assert_eq!(referenced_frame("f3e12"), Some(3));
        assert_eq!(referenced_frame("e12"), None);
        assert_eq!(referenced_frame("fe12"), None);
        assert_eq!(referenced_frame("f3e12 "), None);
    }
}
