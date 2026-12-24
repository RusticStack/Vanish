//! The app keeps the pictures it has drawn, up to a quarter of a gigabyte, because most come back.
//! Those of a page never do: a video in one would fill all of that within seconds.

use std::cell::Cell;

use nsh_core::image::budget;

/// Room for the picture a page shows, the one before it and the app's own small ones.
const LIMIT: usize = 64 << 20;

thread_local! {
    /// How many pages are shown, and the usual limit.
    static PAGES: Cell<(usize, usize)> = const { Cell::new((0, 0)) };
}

/// Keeps few pictures while a page is shown.
pub(crate) struct FewPictures(());

impl FewPictures {
    pub(crate) fn new() -> Self {
        let (pages, usual) = PAGES.get();
        let usual = if pages == 0 { budget().limit() } else { usual };
        PAGES.set((pages + 1, usual));
        budget().set_limit(usual.min(LIMIT));
        Self(())
    }
}

impl Drop for FewPictures {
    fn drop(&mut self) {
        let (pages, usual) = PAGES.get();
        PAGES.set((pages - 1, usual));
        if pages == 1 {
            budget().clear();
            budget().set_limit(usual);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_usual_limit_comes_back_after_the_last_page() {
        let usual = budget().limit();
        let first = FewPictures::new();
        let second = FewPictures::new();
        assert_eq!(budget().limit(), usual.min(LIMIT));
        drop(first);
        assert_eq!(budget().limit(), usual.min(LIMIT));
        drop(second);
        assert_eq!(budget().limit(), usual);
    }
}
