//! What a page asks: its dialogs, and the sign-in prompts of its servers.

use std::sync::Arc;

use serde::Deserialize;
use serde_json::json;
use serde_json::value::RawValue;
use vanish_contracts::PreviewAutomationStatusDialog;
use vanish_preview_wire::stream::{self, DialogAnswer};

use super::tab::Tab;
use crate::cdp::{Ignored, Session};
use crate::error::OperationError;
use crate::page;
use crate::text::graphemes;

const TEXT_LIMIT: usize = 4_000;

#[derive(Clone)]
pub(crate) struct Dialog {
    id: String,
    pub(crate) kind: String,
    message: String,
    default_value: String,
    pub(crate) sign_in: Option<SignIn>,
}

/// A request a server answered with a sign-in. A name and a password go straight to the browser;
/// they are kept nowhere and told to nobody.
#[derive(Clone)]
pub(crate) struct SignIn {
    pub(crate) id: String,
    request: String,
    session: Session,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AuthRequired {
    request_id: String,
    auth_challenge: Challenge,
}

#[derive(Deserialize)]
struct Challenge {
    source: Option<String>,
    origin: String,
    #[serde(default)]
    realm: String,
}

impl Dialog {
    pub(crate) fn shown(&self) -> stream::Dialog {
        stream::Dialog {
            dialog_id: self.id.clone(),
            r#type: self.kind.clone(),
            message: graphemes(&self.message, TEXT_LIMIT).to_owned(),
            default_value: graphemes(&self.default_value, TEXT_LIMIT).to_owned(),
            auth_challenge_id: self.sign_in.as_ref().map(|sign_in| sign_in.id.clone()),
        }
    }

    pub(crate) fn status(&self) -> PreviewAutomationStatusDialog {
        let shown = self.shown();
        PreviewAutomationStatusDialog {
            r#type: shown.r#type,
            message: shown.message,
            default_value: shown.default_value,
            auth_challenge_id: shown.auth_challenge_id,
        }
    }
}

impl SignIn {
    fn cancel(&self) {
        self.session.post(
            "Fetch.continueWithAuth",
            json!({
                "requestId": self.request,
                "authChallengeResponse": { "response": "CancelAuth" },
            }),
        );
    }
}

fn id() -> String {
    uuid::Uuid::new_v4().to_string()
}

impl Tab {
    pub(super) fn dialog_opened(self: &Arc<Self>, dialog: page::Dialog<'_>) {
        let before = {
            let mut state = self.state();
            if state.closing && dialog.kind == "beforeunload" {
                // That it closes is decided already.
                drop(state);
                let tab = Arc::clone(self);
                self.runtime.spawn(async move {
                    // The dialog may have ended with the page.
                    let _ = tab.page.answer_dialog(true, None).await;
                });
                return;
            }
            state.dialog.replace(Dialog {
                id: id(),
                kind: dialog.kind.to_owned(),
                message: dialog.message.to_owned(),
                default_value: dialog.default_value.to_owned(),
                sign_in: None,
            })
        };
        if let Some(sign_in) = before.and_then(|dialog| dialog.sign_in) {
            sign_in.cancel();
        }
        self.dialogs.send_modify(|count| *count += 1);
        self.tell_control();
    }

    /// The page's dialog is gone, answered or not.
    pub(super) fn dialog_closed(&self) {
        let closed = self
            .state()
            .dialog
            .take_if(|dialog| dialog.sign_in.is_none())
            .is_some();
        if closed {
            self.void_refs();
            self.tell_control();
        }
    }

    pub(super) fn sign_in_required(&self, session: &Session, params: &RawValue) {
        let Ok(event) = serde_json::from_str::<AuthRequired>(params.get()) else {
            tracing::warn!("a sign-in prompt of the preview browser is unreadable");
            return;
        };
        let sign_in = SignIn {
            id: id(),
            request: event.request_id,
            session: session.clone(),
        };
        let Challenge {
            source,
            origin,
            realm,
        } = event.auth_challenge;
        {
            let mut state = self.state();
            // Only one question can be answered at a time.
            if state.closing || state.dialog.is_some() {
                drop(state);
                sign_in.cancel();
                return;
            }
            let from = if source.as_deref() == Some("Proxy") {
                "The proxy "
            } else {
                ""
            };
            let says = if realm.is_empty() {
                String::new()
            } else {
                format!(" It says: {realm}")
            };
            state.dialog = Some(Dialog {
                id: id(),
                kind: "auth".to_owned(),
                message: format!("{from}{origin} asks you to sign in.{says}"),
                default_value: String::new(),
                sign_in: Some(sign_in),
            });
        }
        self.tell_control();
        self.prompts.send_modify(|count| *count += 1);
    }

    /// Gives up a sign-in, as its navigation gave way to another one.
    pub(super) fn drop_sign_in(&self) {
        let dropped = self
            .state()
            .dialog
            .take_if(|dialog| dialog.sign_in.is_some())
            .and_then(|dialog| dialog.sign_in);
        if let Some(sign_in) = dropped {
            sign_in.cancel();
            self.tell_control();
        }
    }

    fn forget_dialog(&self, id: &str) -> bool {
        self.state()
            .dialog
            .take_if(|dialog| dialog.id == id)
            .is_some()
    }

    pub(crate) async fn answer_dialog(&self, answer: &DialogAnswer) -> Result<(), OperationError> {
        let Some(dialog) = self.state().dialog.clone() else {
            return Err(OperationError::failed("No dialog is pending."));
        };
        let other_challenge = dialog.sign_in.as_ref().map(|sign_in| &sign_in.id)
            != answer.auth_challenge_id.as_ref();
        let other_dialog = answer.dialog_id.as_ref().is_some_and(|id| *id != dialog.id);
        if other_challenge || other_dialog {
            return Err(OperationError::failed(
                "The browser dialog has changed. Read its current status before responding.",
            ));
        }
        let answered: Result<(), OperationError> = if let Some(sign_in) = &dialog.sign_in {
            // A wrong password is asked for again at once, so the prompt goes first.
            self.forget_dialog(&dialog.id);
            let response = if answer.accept {
                json!({
                    "response": "ProvideCredentials",
                    "username": answer.username.as_deref().unwrap_or_default(),
                    "password": answer.password.as_deref().unwrap_or_default(),
                })
            } else {
                json!({ "response": "CancelAuth" })
            };
            sign_in
                .session
                .call::<Ignored>(
                    "Fetch.continueWithAuth",
                    json!({
                        "requestId": sign_in.request,
                        "authChallengeResponse": response,
                    }),
                )
                .await
                .map(drop)
                .map_err(Into::into)
        } else {
            let answered = self
                .page
                .answer_dialog(answer.accept, answer.prompt_text.as_deref())
                .await;
            if answered.is_ok() {
                self.forget_dialog(&dialog.id);
            }
            answered.map_err(Into::into)
        };
        let gone = self
            .state()
            .dialog
            .as_ref()
            .is_none_or(|open| open.id != dialog.id);
        if gone {
            self.void_refs();
            self.tell_control();
        }
        answered
    }
}
