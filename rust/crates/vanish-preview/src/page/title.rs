//! Watches a document's title: a change fires no event of the browser.

use serde_json::{Value, json};

use super::model::{MAIN, World};
use super::{Page, PageEvent};

/// Longer titles are cut, in UTF-16 units.
pub(crate) const TITLE_LIMIT: usize = 512;
pub(super) const BINDING: &str = "__vanishTitleChanged";
const SCRIPT: &str = include_str!("title.js");

impl Page {
    /// Reports one [`PageEvent::TitleChanged`] when the main document's title is no longer
    /// `reported`. A title that is watched already is not watched twice.
    pub async fn watch_title(&self, reported: &str) {
        let Ok(context) = self.world(MAIN, World::Own).await else {
            return;
        };
        {
            let mut model = self.model();
            if let Some((watched, title)) = &model.title_watch
                && std::sync::Arc::ptr_eq(watched, &context)
                && title == reported
            {
                return;
            }
            model.title_watch = Some((std::sync::Arc::clone(&context), reported.to_owned()));
        }
        let script = SCRIPT
            .replace("__limit__", &TITLE_LIMIT.to_string())
            .replace("__binding__", BINDING)
            .replace("__reported__", &json!(reported).to_string());
        if context.evaluate::<Value>(&script).await.is_err() {
            let mut model = self.model();
            if model
                .title_watch
                .as_ref()
                .is_some_and(|(watched, _)| std::sync::Arc::ptr_eq(watched, &context))
            {
                model.title_watch = None;
            }
        }
    }

    /// The document with this world says that its title is another one now.
    pub(super) fn title_changed(&self, context: i64) {
        {
            let mut model = self.model();
            if model
                .title_watch
                .as_ref()
                .is_none_or(|(watched, _)| watched.id != context)
            {
                return;
            }
            model.title_watch = None;
        }
        self.report(PageEvent::TitleChanged);
    }
}
