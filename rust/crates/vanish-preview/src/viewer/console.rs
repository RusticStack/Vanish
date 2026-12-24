//! The page's console, for a viewer that shows it.

use std::time::Duration;

use vanish_preview_wire::stream::FromServer;

use super::{Viewer, lock};

/// A page can log faster than anybody reads: what comes within this time goes out together.
const TOGETHER: Duration = Duration::from_millis(250);

#[derive(Default)]
pub(super) struct Console {
    /// The last line the viewer has; none while it does not ask.
    after: Option<u64>,
    /// New lines are about to be told.
    waits: bool,
}

impl Viewer {
    pub(super) fn follow_console(&self, after: Option<u64>) {
        lock(&self.console).after = after;
        self.tell_console();
    }

    /// The page logged a line.
    pub(crate) fn logged(&self) {
        let (Some(tab), Some(viewer)) = (self.tab.upgrade(), self.this.upgrade()) else {
            return;
        };
        let mut console = lock(&self.console);
        if console.after.is_none() || std::mem::replace(&mut console.waits, true) {
            return;
        }
        drop(console);
        tab.runtime.spawn(async move {
            tokio::time::sleep(TOGETHER).await;
            viewer.tell_console();
        });
    }

    fn tell_console(&self) {
        let Some(tab) = self.tab.upgrade() else {
            return;
        };
        let mut console = lock(&self.console);
        console.waits = false;
        let Some(after) = console.after else {
            return;
        };
        let lines = tab.console_after(after);
        if let Some(last) = lines.last() {
            console.after = Some(last.number);
            self.push(FromServer::Console { lines });
        }
    }
}
