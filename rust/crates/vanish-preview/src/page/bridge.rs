//! Runs functions of `bridge.js` in the frames, next to Playwright's injected script.

use std::sync::Arc;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use serde_json::{Value, json};

use super::model::{Context, FrameKey, World};
use super::{Page, PageError};
use crate::cdp::{CdpError, Ignored, Session};

/// The unchanged script of playwright-core 1.64.1; see `playwright/LICENSE`.
pub(crate) const INJECTED: &str = include_str!("../playwright/injectedScript.js");
const BRIDGE: &str = include_str!("bridge.js");

#[derive(Clone)]
pub(crate) struct Bridge {
    pub(crate) context: Arc<Context>,
    object: Arc<str>,
}

pub(crate) enum Argument<'a> {
    Value(Value),
    Element(&'a Element),
}

impl<T: Into<Value>> From<T> for Argument<'_> {
    fn from(value: T) -> Self {
        Self::Value(value.into())
    }
}

impl<'a> From<&'a Element> for Argument<'a> {
    fn from(element: &'a Element) -> Self {
        Self::Element(element)
    }
}

impl Serialize for Argument<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        enum Wire<'a> {
            Value(&'a Value),
            ObjectId(&'a str),
        }
        match self {
            Self::Value(value) => Wire::Value(value),
            Self::Element(element) => Wire::ObjectId(&element.object),
        }
        .serialize(serializer)
    }
}

/// An object in a page, let go when dropped.
pub(crate) struct Handle {
    session: Session,
    object: Arc<str>,
}

impl Drop for Handle {
    fn drop(&mut self) {
        self.session.post(
            "Runtime.releaseObject",
            json!({ "objectId": &*self.object }),
        );
    }
}

impl Handle {
    pub(crate) fn id(&self) -> &str {
        &self.object
    }

    /// Scrolls until a place in this element is in sight, in every box and frame around it.
    pub(crate) async fn scroll_to(&self, place: &impl Serialize) -> Result<(), PageError> {
        self.session
            .call::<Ignored>(
                "DOM.scrollIntoViewIfNeeded",
                json!({ "objectId": &*self.object, "rect": place }),
            )
            .await?;
        Ok(())
    }
}

/// An element of a page. It keeps its identity while the document lives, attached or not.
pub struct Element {
    pub(crate) bridge: Bridge,
    object: Arc<str>,
    _handle: Handle,
}

impl Element {
    #[must_use]
    pub fn frame(&self) -> FrameKey {
        self.bridge.context.frame
    }

    pub(crate) fn session(&self) -> &Session {
        &self.bridge.context.session
    }

    #[must_use]
    pub fn object(&self) -> &str {
        &self.object
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Evaluated<'a> {
    #[serde(borrow)]
    result: Remote<'a>,
    exception_details: Option<Exception>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Remote<'a> {
    subtype: Option<String>,
    #[serde(borrow)]
    value: Option<&'a RawValue>,
    object_id: Option<Arc<str>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Exception {
    text: String,
    exception: Option<Thrown>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Thrown {
    description: Option<String>,
    value: Option<Value>,
}

impl Exception {
    pub(crate) fn message(&self) -> String {
        match &self.exception {
            Some(thrown) => match (&thrown.description, &thrown.value) {
                (Some(description), _) => description.clone(),
                (None, Some(Value::String(text))) => text.clone(),
                (None, Some(value)) => value.to_string(),
                (None, None) => self.text.clone(),
            },
            None => self.text.clone(),
        }
    }
}

/// What came back, still as the browser wrote it.
struct Answer {
    raw: Box<RawValue>,
}

impl Answer {
    fn read(&self) -> Result<Evaluated<'_>, PageError> {
        let answer: Evaluated<'_> = serde_json::from_str(self.raw.get())
            .map_err(|error| PageError::Script(format!("unreadable answer: {error}")))?;
        match &answer.exception_details {
            Some(exception) => Err(PageError::Script(exception.message())),
            None => Ok(answer),
        }
    }
}

/// As Playwright's `rewriteError`: a refusal is a document that went away, and may be tried again.
fn rewritten(error: CdpError) -> PageError {
    match error {
        CdpError::Refused { message, .. }
            if message.contains("Object reference chain is too long") =>
        {
            PageError::Script(
                "Cannot serialize result: object reference chain is too long.".to_owned(),
            )
        }
        CdpError::Refused { .. } => PageError::Other(
            "Execution context was destroyed, most likely because of a navigation.".to_owned(),
        ),
        error => error.into(),
    }
}

impl Context {
    async fn ask(&self, method: &'static str, params: Value) -> Result<Answer, PageError> {
        self.ask_with(method, &params).await
    }

    async fn ask_with(
        &self,
        method: &'static str,
        params: &impl Serialize,
    ) -> Result<Answer, PageError> {
        let answer = self.session.call::<Box<RawValue>>(method, params);
        let mut gone = self.gone.subscribe();
        tokio::select! {
            biased;
            answer = answer => Ok(Answer { raw: answer.map_err(rewritten)? }),
            _ = gone.wait_for(|gone| *gone) => Err(PageError::Other(
                "Execution context was destroyed, most likely because of a navigation.".to_owned(),
            )),
        }
    }

    pub(crate) async fn bridge(self: &Arc<Self>) -> Result<Bridge, PageError> {
        let object = self
            .bridge
            .get_or_try_init(|| async {
                let options = json!({
                    "isUnderTest": false,
                    "sdkLanguage": "javascript",
                    "frameSeq": self.seq,
                    "testIdAttributeName": "data-testid",
                    "stableRafCount": 1,
                    "browserName": "chromium",
                    "shouldPrependErrorPrefix": false,
                    "isUtilityWorld": self.world == World::Own,
                    "customEngines": [],
                });
                let expression = format!(
                    "(() => {{\nconst module = {{}};\n{INJECTED}\nconst injected = new (module.exports.InjectedScript())(globalThis, {options});\n{BRIDGE}\n}})()"
                );
                let answer = self
                    .ask(
                        "Runtime.evaluate",
                        json!({ "expression": expression, "contextId": self.id }),
                    )
                    .await?;
                let id = answer.read()?.result.object_id;
                id.ok_or_else(|| PageError::Script("the injected script is missing".to_owned()))
            })
            .await?;
        Ok(Bridge {
            context: Arc::clone(self),
            object: Arc::clone(object),
        })
    }

    /// Evaluates an expression of ours and returns its JSON value.
    pub(crate) async fn evaluate<T: DeserializeOwned>(
        &self,
        expression: &str,
    ) -> Result<T, PageError> {
        let answer = self
            .ask(
                "Runtime.evaluate",
                json!({
                    "expression": expression,
                    "contextId": self.id,
                    "returnByValue": true,
                    "awaitPromise": true,
                }),
            )
            .await?;
        value(answer.read()?.result.value)
    }

    /// Calls a function given as source and returns its JSON value.
    pub(crate) async fn call<T: DeserializeOwned>(
        &self,
        function: &str,
        arguments: Vec<Argument<'_>>,
    ) -> Result<T, PageError> {
        let answer = self
            .ask(
                "Runtime.callFunctionOn",
                json!({
                    "functionDeclaration": function,
                    "executionContextId": self.id,
                    "arguments": arguments,
                    "returnByValue": true,
                    "awaitPromise": true,
                    "userGesture": true,
                }),
            )
            .await?;
        value(answer.read()?.result.value)
    }

    /// Calls a function given as source and keeps what it returns in the page.
    pub(crate) async fn call_handle(
        &self,
        function: &str,
        arguments: Vec<Argument<'_>>,
    ) -> Result<Option<Handle>, PageError> {
        let answer = self
            .ask(
                "Runtime.callFunctionOn",
                json!({
                    "functionDeclaration": function,
                    "executionContextId": self.id,
                    "arguments": arguments,
                    "awaitPromise": true,
                    "userGesture": true,
                }),
            )
            .await?;
        let id = answer.read()?.result.object_id;
        Ok(id.map(|object| Handle {
            session: self.session.clone(),
            object,
        }))
    }
}

fn value<T: DeserializeOwned>(value: Option<&RawValue>) -> Result<T, PageError> {
    serde_json::from_str(value.map_or("null", RawValue::get))
        .map_err(|error| PageError::Script(format!("unexpected result: {error}")))
}

impl Bridge {
    async fn call(
        &self,
        name: &str,
        arguments: Vec<Argument<'_>>,
        by_value: bool,
    ) -> Result<Answer, PageError> {
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Call<'a> {
            function_declaration: String,
            object_id: &'a str,
            arguments: Vec<Argument<'a>>,
            return_by_value: bool,
            await_promise: bool,
            user_gesture: bool,
        }
        self.context
            .ask_with(
                "Runtime.callFunctionOn",
                &Call {
                    function_declaration: format!(
                        "function(...all) {{ return this.{name}(...all); }}"
                    ),
                    object_id: &self.object,
                    arguments,
                    return_by_value: by_value,
                    await_promise: true,
                    user_gesture: true,
                },
            )
            .await
    }

    pub(crate) async fn value<T: DeserializeOwned>(
        &self,
        name: &str,
        arguments: Vec<Argument<'_>>,
    ) -> Result<T, PageError> {
        let answer = self.call(name, arguments, true).await?;
        value(answer.read()?.result.value)
    }

    /// An object the function returned, or nothing.
    pub(crate) async fn handle(
        &self,
        name: &str,
        arguments: Vec<Argument<'_>>,
    ) -> Result<Option<Handle>, PageError> {
        let answer = self.call(name, arguments, false).await?;
        let id = answer.read()?.result.object_id;
        Ok(id.map(|object| Handle {
            session: self.context.session.clone(),
            object,
        }))
    }

    /// An element the function returned, or nothing.
    pub(crate) async fn element(
        &self,
        name: &str,
        arguments: Vec<Argument<'_>>,
    ) -> Result<Option<Element>, PageError> {
        let answer = self.call(name, arguments, false).await?;
        let remote = answer.read()?.result;
        if remote.subtype.as_deref() != Some("node") {
            return Ok(None);
        }
        Ok(remote.object_id.map(|object| self.adopted(object)))
    }

    /// An element a function given as source returned, or nothing.
    pub(crate) async fn pick(
        &self,
        function: &str,
        arguments: Vec<Argument<'_>>,
    ) -> Result<Option<Element>, PageError> {
        let handle = self.context.call_handle(function, arguments).await?;
        Ok(handle.map(|handle| Element {
            bridge: self.clone(),
            object: Arc::clone(&handle.object),
            _handle: handle,
        }))
    }

    /// Calls a method of an object the page keeps for us.
    pub(crate) async fn method<T: DeserializeOwned>(
        &self,
        object: &str,
        name: &str,
    ) -> Result<T, PageError> {
        let answer = self
            .context
            .ask(
                "Runtime.callFunctionOn",
                json!({
                    "functionDeclaration": format!("function() {{ return this.{name}(); }}"),
                    "objectId": object,
                    "returnByValue": true,
                    "awaitPromise": true,
                    "userGesture": true,
                }),
            )
            .await?;
        value(answer.read()?.result.value)
    }

    fn adopted(&self, object: Arc<str>) -> Element {
        Element {
            bridge: self.clone(),
            object: Arc::clone(&object),
            _handle: Handle {
                session: self.context.session.clone(),
                object,
            },
        }
    }

    /// The element behind a node id of the frame's process.
    pub(crate) async fn resolve(&self, node: i64) -> Result<Element, PageError> {
        #[derive(Deserialize)]
        struct Resolved {
            object: Object,
        }
        #[derive(Deserialize)]
        struct Object {
            subtype: Option<String>,
            #[serde(rename = "objectId")]
            object_id: Option<Arc<str>>,
        }
        let missing = || {
            PageError::Other("Unable to adopt element handle from a different document".to_owned())
        };
        let resolved: Resolved = self
            .context
            .session
            .call(
                "DOM.resolveNode",
                json!({ "backendNodeId": node, "executionContextId": self.context.id }),
            )
            .await
            .map_err(|error| {
                if error.is_closed() {
                    error.into()
                } else {
                    missing()
                }
            })?;
        match resolved.object {
            Object {
                subtype: Some(subtype),
                object_id: Some(object),
            } if subtype != "null" => Ok(self.adopted(object)),
            _ => Err(missing()),
        }
    }
}

impl Page {
    /// Waits for the frame's document to have the world.
    pub(crate) async fn world(
        &self,
        frame: FrameKey,
        world: World,
    ) -> Result<Arc<Context>, PageError> {
        self.until(|model| match model.frames.get(&frame) {
            Some(frame) => frame.context(world).cloned().map(Ok),
            None => Some(Err(PageError::Other("Frame was detached".to_owned()))),
        })
        .await?
    }

    pub(crate) async fn bridge(&self, frame: FrameKey) -> Result<Bridge, PageError> {
        self.world(frame, World::Own).await?.bridge().await
    }

    pub(crate) async fn main_bridge(&self) -> Result<Bridge, PageError> {
        self.bridge(super::model::MAIN).await
    }
}

#[cfg(test)]
mod tests {
    use sha2::{Digest as _, Sha256};

    #[test]
    fn the_injected_script_is_the_file_playwright_published() {
        assert_eq!(
            crate::install::hex(&Sha256::digest(super::INJECTED)),
            "852e40f938e72e6129b6c9a8bde3f4cc6cfe5cecb5ac734b6b06c8ad1fde42bf"
        );
    }
}
