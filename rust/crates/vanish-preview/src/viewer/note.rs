//! A note on a page: the viewer marks elements, regions and drawings over it, tries other styles,
//! and gets what the marks are about with a picture. The page hears of none of that input.

use std::sync::{Arc, LazyLock};
use std::time::Duration;

use regex::Regex;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use vanish_contracts::{
    ElementContextDetails, ElementContextSource,
    PreviewAnnotationContextRecordStyleChangeDetailsItem as StyleChange,
};
use vanish_preview_wire::stream::{
    FromServer, FromViewer, KeyAction, MouseAction, MouseButton, Note, NoteMarks, NoteTool,
};

use super::picture::{Format, capture_encoded};
use super::select::{self, Press};
use super::{Viewer, lock};
use crate::error::OperationError;
use crate::page::{MAIN, Page, World};
use crate::tabs::Tab;
use crate::text::prefix;

const SCRIPT: &str = include_str!("note.js");
/// Reads a component's name, its place in the source and the styles; see `react-grab/NOTICE`.
const CONTEXT: &str = include_str!("../react-grab/elementContext.js");
/// A page's own code can keep this waiting for ever.
const CONTEXT_TIMEOUT: Duration = Duration::from_secs(5);
const PICTURE_TIMEOUT: Duration = Duration::from_secs(5);

const MOST_ELEMENTS: usize = 50;
const MOST_CHANGES: usize = 200;
const MOST_FRAMES: usize = 50;
/// UTF-16 units of the texts, as the record of a message takes them.
const SHORT: usize = 2048;
const LONG: usize = 4000;
const TAG: usize = 255;

/// The script in the page, and what the mouse does.
#[derive(Clone)]
pub(super) struct Noting {
    script: Press,
    tool: NoteTool,
}

#[derive(Deserialize)]
struct Marked {
    /// Nothing when that did not change.
    marks: Option<NoteMarks>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Found {
    page_url: String,
    page_title: String,
    elements: Vec<FoundElement>,
    changes: Vec<FoundChange>,
    regions: u32,
    strokes: u32,
    /// The part of the window with the marks; none when all are out of sight.
    area: Option<Value>,
}

#[derive(Deserialize)]
struct FoundElement {
    id: String,
    tag: String,
    html: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FoundChange {
    target_id: String,
    property: String,
    previous_value: String,
    value: String,
}

/// Asks the script. Nothing when the page is gone.
async fn ask<T: DeserializeOwned + Send + 'static>(
    page: &Page,
    script: &Press,
    method: &str,
    arguments: &[Value],
) -> Option<T> {
    let function = format!("function (...all) {{ return this.{method}(...all); }}");
    let arguments: Vec<Value> = arguments
        .iter()
        .map(|argument| json!({ "value": argument }))
        .collect();
    select::call(page, script, &function, Value::Array(arguments), true).await
}

impl Viewer {
    /// Does what belongs to a note. What it gives back is for the page.
    pub(super) async fn note(
        &self,
        tab: &Arc<Tab>,
        message: FromViewer,
    ) -> Result<Option<FromViewer>, OperationError> {
        let noting = lock(&self.hands).note.clone();
        let Some(noting) = noting else {
            match message {
                FromViewer::Note { tool: Some(tool) } => self.start_note(tab, tool).await?,
                FromViewer::Note { tool: None }
                | FromViewer::NoteStyle { .. }
                | FromViewer::NoteDone => {}
                message => return Ok(Some(message)),
            }
            return Ok(None);
        };
        let script = &noting.script;
        let (method, arguments) = match message {
            FromViewer::Note { tool: Some(tool) } => {
                self.use_tool(tab, script, tool).await;
                return Ok(None);
            }
            FromViewer::Note { tool: None } => {
                self.end_note(&tab.page).await;
                return Ok(None);
            }
            FromViewer::NoteDone => {
                self.finish_note(tab, script).await;
                return Ok(None);
            }
            FromViewer::NoteStyle { property, value } => {
                ("style", vec![property.into(), value.into()])
            }
            FromViewer::Mouse {
                action,
                x,
                y,
                button,
                modifiers,
                ..
            } => match (action, button) {
                (MouseAction::Move, _) => ("move", vec![x.into(), y.into()]),
                (MouseAction::Down, MouseButton::Left) => (
                    "down",
                    vec![x.into(), y.into(), (modifiers & 8 != 0).into()],
                ),
                (MouseAction::Up, MouseButton::Left) => ("up", vec![x.into(), y.into()]),
                _ => return Ok(None),
            },
            FromViewer::Key {
                action,
                key,
                modifiers,
                ..
            } => {
                let pressed = action == KeyAction::Down && modifiers & 7 == 0;
                let tool = match key.to_ascii_lowercase().as_str() {
                    _ if !pressed => return Ok(None),
                    "escape" => {
                        self.end_note(&tab.page).await;
                        return Ok(None);
                    }
                    "v" => NoteTool::Select,
                    "r" => NoteTool::Region,
                    "d" => NoteTool::Draw,
                    "e" => NoteTool::Erase,
                    _ => return Ok(None),
                };
                self.use_tool(tab, script, tool).await;
                return Ok(None);
            }
            FromViewer::Text { .. }
            | FromViewer::Probe { .. }
            | FromViewer::ChooseOption { .. } => return Ok(None),
            message => {
                if matches!(
                    message,
                    FromViewer::Navigate { .. }
                        | FromViewer::History { .. }
                        | FromViewer::Reload { .. }
                ) {
                    self.end_note(&tab.page).await;
                }
                return Ok(Some(message));
            }
        };
        let marked = ask::<Marked>(&tab.page, script, method, &arguments).await;
        self.tell_marks(&tab.page, noting.tool, marked).await;
        Ok(None)
    }

    /// Without an answer the page is gone, or its script failed: the note ends.
    async fn tell_marks(&self, page: &Page, tool: NoteTool, marked: Option<Marked>) {
        match marked {
            Some(Marked { marks: None }) => {}
            Some(Marked { marks: Some(marks) }) => self.push(FromServer::Note {
                tool: Some(tool),
                marks,
            }),
            None => self.end_note(page).await,
        }
    }

    fn forget_note(&self) {
        if lock(&self.hands).note.take().is_some() {
            self.push(FromServer::Note {
                tool: None,
                marks: NoteMarks::default(),
            });
        }
    }

    async fn start_note(&self, tab: &Arc<Tab>, tool: NoteTool) -> Result<(), OperationError> {
        // A question of the page keeps it from running anything.
        if tab.state().dialog.is_some() {
            return Ok(());
        }
        let world = tab.page.world(MAIN, World::Own).await?;
        let Some(script) = world.call_handle(SCRIPT, vec![]).await? else {
            return Ok(());
        };
        let script = Arc::new(script);
        lock(&self.hands).note = Some(Noting {
            script: Arc::clone(&script),
            tool,
        });
        self.use_tool(tab, &script, tool).await;
        Ok(())
    }

    async fn use_tool(&self, tab: &Tab, script: &Press, tool: NoteTool) {
        if let Some(noting) = &mut lock(&self.hands).note {
            noting.tool = tool;
        }
        let marked = ask::<Marked>(&tab.page, script, "use", &[json!(tool)]).await;
        self.tell_marks(&tab.page, tool, marked).await;
    }

    /// Takes the marks and the tried styles off the page.
    pub(super) async fn end_note(&self, page: &Page) {
        let noting = lock(&self.hands).note.clone();
        if let Some(noting) = noting {
            // Nothing comes back, also when the page is gone.
            let _ = ask::<Value>(page, &noting.script, "end", &[]).await;
            self.forget_note();
        }
    }

    async fn finish_note(&self, tab: &Arc<Tab>, script: &Press) {
        let page = &tab.page;
        if let Some(found) = ask::<Found>(page, script, "finish", &[]).await {
            let contexts = tokio::time::timeout(
                CONTEXT_TIMEOUT,
                contexts(page, script, found.elements.len().min(MOST_ELEMENTS)),
            );
            let contexts = contexts.await.ok().flatten().unwrap_or_default();
            let picture = match &found.area {
                Some(area) => self.picture_of_note(tab, script, area).await,
                None => None,
            };
            self.push(FromServer::Noted(Box::new(note(found, &contexts, picture))));
        }
        self.end_note(page).await;
    }

    async fn picture_of_note(&self, tab: &Tab, script: &Press, area: &Value) -> Option<String> {
        let whole = {
            let _turn = tab.capture.lock().await;
            capture_encoded(&self.session, Format::Png, PICTURE_TIMEOUT).await
        };
        let whole = whole
            .inspect_err(|error| tracing::warn!(%error, "a note on a page has no picture"))
            .ok()?;
        ask(&tab.page, script, "cut", &[whole.into(), area.clone()]).await
    }
}

/// What the page's own world knows about the elements: React keeps its data there. All of it is
/// the page's word.
async fn contexts(page: &Page, script: &Press, count: usize) -> Option<Vec<Value>> {
    #[derive(Deserialize)]
    struct Answer {
        result: Remote,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Remote {
        object_id: Option<String>,
        value: Option<Vec<Value>>,
    }
    #[derive(Deserialize)]
    struct Described {
        node: Node,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Node {
        backend_node_id: i64,
    }
    #[derive(Deserialize)]
    struct Resolved {
        object: Object,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Object {
        object_id: String,
    }
    const GROUP: &str = "vanish-note";

    let session = page.session();
    let world = page.world(MAIN, World::Main).await.ok()?;
    let mut elements = Vec::with_capacity(count);
    for index in 0..count {
        let element = async {
            let answer: Answer = session
                .call(
                    "Runtime.callFunctionOn",
                    json!({
                        "objectId": script.id(),
                        "functionDeclaration": "function (index) { return this.element(index); }",
                        "arguments": [{ "value": index }],
                        "objectGroup": GROUP,
                    }),
                )
                .await
                .ok()?;
            let described: Described = session
                .call(
                    "DOM.describeNode",
                    json!({ "objectId": answer.result.object_id? }),
                )
                .await
                .ok()?;
            let resolved: Resolved = session
                .call(
                    "DOM.resolveNode",
                    json!({
                        "backendNodeId": described.node.backend_node_id,
                        "executionContextId": world.id,
                        "objectGroup": GROUP,
                    }),
                )
                .await
                .ok()?;
            Some(resolved.object.object_id)
        };
        elements.push(match element.await {
            Some(id) => json!({ "objectId": id }),
            None => json!({ "value": null }),
        });
    }
    let read = format!(
        "async function (...elements) {{ {CONTEXT}
        const read = async (element) => {{
          const {{ selector, htmlPreview, componentName, styles, stack }} = await context.elementContext(element);
          const frames = stack?.map(({{ functionName, fileName, lineNumber, columnNumber }}) => ({{ functionName, fileName, lineNumber, columnNumber }}));
          return {{ selector, htmlPreview, componentName, styles, stack: frames?.slice(0, {MOST_FRAMES}) }};
        }};
        return Promise.all(elements.map((element) => (element ? read(element).catch(() => null) : null)));
        }}"
    );
    let answer = session.call::<Answer>(
        "Runtime.callFunctionOn",
        json!({
            "executionContextId": world.id,
            "functionDeclaration": read,
            "arguments": elements,
            "awaitPromise": true,
            "returnByValue": true,
        }),
    );
    let answer = answer.await.ok();
    session.post(
        "Runtime.releaseObjectGroup",
        json!({ "objectGroup": GROUP }),
    );
    answer?.result.value
}

/// The address of a file the server shows holds a key to it, which must not stay in a chat.
fn without_keys(text: &str) -> std::borrow::Cow<'_, str> {
    #[allow(clippy::unwrap_used)]
    static KEY: LazyLock<Regex> = LazyLock::new(|| {
        let forms = [("/", r"\."), ("%2F", r"\."), (r"\\/", r"\\\.")];
        let forms = forms.map(|(slash, dot)| {
            format!(r"({slash}api{slash}assets){slash}[\w-]+{dot}[\w-]{{43}}({slash}|$)")
        });
        Regex::new(&format!("(?i){}", forms.join("|"))).unwrap()
    });
    KEY.replace_all(text, "$1$2$3$4$5$6")
}

fn cut(text: &str, units: usize) -> String {
    let text = without_keys(text);
    let short = prefix(&text, units);
    if short.len() == text.len() {
        return text.into_owned();
    }
    format!("{}…", prefix(&text, units - 1))
}

fn cut_block(text: &str) -> String {
    cut(text.replace("\r\n", "\n").trim_matches('\n'), LONG)
}

fn short(value: &Value) -> Option<String> {
    let text = value.as_str()?.trim();
    (!text.is_empty()).then(|| cut(text, SHORT))
}

fn note(found: Found, contexts: &[Value], picture: Option<String>) -> Note {
    let title = found.page_title.trim();
    let page_title = (!title.is_empty()).then(|| cut(title, SHORT));
    let page_url = cut(&found.page_url, SHORT);
    let mut selectors = std::collections::HashMap::new();
    let mut element_ids = Vec::new();
    let elements = found.elements.into_iter().take(MOST_ELEMENTS).enumerate();
    let elements = elements.map(|(at, element)| {
        let context = contexts.get(at).unwrap_or(&Value::Null);
        let selector = short(&context["selector"]);
        if let Some(selector) = &selector {
            selectors.insert(element.id.clone(), selector.clone());
        }
        element_ids.push(element.id);
        let source = context["stack"].get(0).map(|frame| ElementContextSource {
            function_name: short(&frame["functionName"]),
            file_name: short(&frame["fileName"]),
            line_number: frame["lineNumber"].as_u64(),
            column_number: frame["columnNumber"].as_u64(),
        });
        ElementContextDetails {
            page_url: page_url.clone(),
            page_title: page_title.clone(),
            tag_name: cut(&element.tag, TAG),
            selector,
            html_preview: cut_block(context["htmlPreview"].as_str().unwrap_or(&element.html)),
            component_name: short(&context["componentName"]),
            source,
            styles: cut_block(context["styles"].as_str().unwrap_or_default()),
        }
    });
    let elements = elements.collect();
    let changes = found.changes.into_iter().take(MOST_CHANGES);
    let style_changes = changes.map(|change| StyleChange {
        selector: selectors.get(&change.target_id).cloned(),
        target_id: change.target_id,
        property: cut(&change.property, SHORT),
        previous_value: cut(&change.previous_value, LONG),
        value: cut(&change.value, LONG),
    });
    let style_changes = style_changes.collect();
    Note {
        page_url,
        page_title,
        elements,
        element_ids,
        regions: found.regions,
        strokes: found.strokes,
        style_changes,
        picture,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_of_files_do_not_stay_in_a_note() {
        let key = format!("eyJh-_x.{}", "k".repeat(43));
        for (with, without) in [
            (
                format!("http://h:1/api/assets/{key}/a/b.html"),
                "http://h:1/api/assets/a/b.html",
            ),
            (
                format!("%2Fapi%2Fassets%2F{key}%2Fa.epub"),
                "%2Fapi%2Fassets%2Fa.epub",
            ),
            (
                format!(r"\/api\/assets\/{}\/a", key.replace('.', r"\.")),
                r"\/api\/assets\/a",
            ),
            (format!("/api/assets/{key}"), "/api/assets"),
            (
                "/api/assets/short.key/a".to_owned(),
                "/api/assets/short.key/a",
            ),
        ] {
            assert_eq!(without_keys(&with), without);
        }
    }

    #[test]
    fn what_a_page_says_about_an_element_is_read_with_care() {
        let found = Found {
            page_url: "http://h/".to_owned(),
            page_title: " ".to_owned(),
            elements: ["a", "b"]
                .map(|id| FoundElement {
                    id: id.to_owned(),
                    tag: "p".to_owned(),
                    html: "<p>".to_owned(),
                })
                .into(),
            changes: vec![FoundChange {
                target_id: "a".to_owned(),
                property: "color".to_owned(),
                previous_value: String::new(),
                value: "red".to_owned(),
            }],
            regions: 1,
            strokes: 0,
            area: None,
        };
        let contexts = [json!({
            "selector": "#a", "htmlPreview": 7, "componentName": " Card ", "styles": "\r\nx",
            "stack": [{ "functionName": "Card", "fileName": "/a.tsx", "lineNumber": 3, "columnNumber": -1 }],
        })];
        let note = note(found, &contexts, None);
        assert_eq!(note.page_title, None);
        let [first, second] = &note.elements[..] else {
            panic!("two elements");
        };
        assert_eq!(first.selector.as_deref(), Some("#a"));
        assert_eq!((&*first.html_preview, &*first.styles), ("<p>", "x"));
        assert_eq!(first.component_name.as_deref(), Some("Card"));
        let source = first.source.as_ref().unwrap();
        assert_eq!((source.line_number, source.column_number), (Some(3), None));
        assert_eq!((&second.selector, &second.source), (&None, &None));
        assert_eq!(note.style_changes[0].selector.as_deref(), Some("#a"));
        assert!(cut(&"x".repeat(3000), SHORT).ends_with("x…"));
    }
}
