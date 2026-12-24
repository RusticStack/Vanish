//! The accessibility tree of a page with its frames, as Playwright writes it for agents.

use std::collections::BTreeMap;
use std::pin::Pin;

use serde::Deserialize;
use serde_json::Value;

use super::model::{FrameKey, MAIN};
use super::selectors::Pauses;
use super::{Page, PageError, Progress};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Tree {
    json: Vec<Value>,
    iframe_refs: Vec<String>,
    iframe_depths: BTreeMap<String, u32>,
}

/// Puts the trees of the frames where the frames are.
fn merge(nodes: &mut [Value], inside: &mut BTreeMap<String, Vec<Value>>) {
    for node in nodes {
        let Some(node) = node.as_object_mut() else {
            continue;
        };
        if node.get("role").is_some_and(|role| role == "iframe")
            && let Some(reference) = node.get("ref").and_then(Value::as_str)
        {
            if let Some(tree) = inside.remove(reference).filter(|tree| !tree.is_empty()) {
                node.insert("children".to_owned(), tree.into());
            }
            continue;
        }
        if let Some(Value::Array(children)) = node.get_mut("children") {
            merge(children, inside);
        }
    }
}

impl Page {
    /// # Errors
    /// When the page does not answer in time.
    pub async fn aria_snapshot(&self, progress: &Progress) -> Result<String, PageError> {
        let tree = self
            .aria_tree(MAIN, "body,frameset".to_owned(), progress)
            .await?;
        self.main_bridge()
            .await?
            .value("yaml", vec![Value::from(tree).into()])
            .await
    }

    /// Boxed: the frames inside are read by the same steps.
    fn aria_tree<'a>(
        &'a self,
        start: FrameKey,
        root: String,
        progress: &'a Progress,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<Value>, PageError>> + Send + 'a>> {
        Box::pin(self.read_aria_tree(start, root, progress))
    }

    async fn read_aria_tree(
        &self,
        start: FrameKey,
        root: String,
        progress: &Progress,
    ) -> Result<Vec<Value>, PageError> {
        let selector = self.selector(&root).await?;
        let mut pauses = Pauses::of(vec![0, 1_000, 2_000, 4_000, 8_000]);
        let (frame, mut tree) = loop {
            let attempt = async {
                let Some(place) = self.place(start, &selector, false).await? else {
                    return Ok(None);
                };
                let tree: Option<Tree> = place
                    .bridge
                    .value("snapshot", vec![place.parsed.into()])
                    .await?;
                Ok::<_, PageError>(tree.map(|tree| (place.bridge.context.frame, tree)))
            };
            match attempt.await {
                Ok(Some(found)) => break found,
                Err(error) if !error.may_retry() => return Err(error),
                Ok(None) | Err(_) => pauses.next().await,
            }
        };
        let refs: Vec<&String> = tree
            .iframe_refs
            .iter()
            .filter(|reference| tree.iframe_depths.contains_key(*reference))
            .collect();
        let inside = refs.iter().map(|reference| {
            let root =
                format!("aria-ref={reference} >> internal:control=enter-frame >> body,frameset");
            // A frame that cannot be read is shown empty.
            async move {
                self.aria_tree(frame, root, progress)
                    .await
                    .unwrap_or_default()
            }
        });
        let inside = futures_util::future::join_all(inside).await;
        let mut inside = refs.into_iter().cloned().zip(inside).collect();
        merge(&mut tree.json, &mut inside);
        Ok(tree.json)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::merge;

    #[test]
    fn the_tree_of_a_frame_goes_where_the_frame_is() {
        let mut nodes = [json!({ "role": "generic", "children": [
            "text",
            { "role": "iframe", "ref": "e3" },
            { "role": "iframe", "ref": "e4" },
        ] })];
        let mut inside = [
            ("e3".to_owned(), vec![json!({ "role": "button" })]),
            ("e4".to_owned(), vec![]),
        ]
        .into();
        merge(&mut nodes, &mut inside);
        assert_eq!(
            nodes,
            [json!({ "role": "generic", "children": [
                "text",
                { "role": "iframe", "ref": "e3", "children": [{ "role": "button" }] },
                { "role": "iframe", "ref": "e4" },
            ] })]
        );
    }
}
