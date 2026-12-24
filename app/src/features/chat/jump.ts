// Going to a message of the chat, which may be in turns that are not loaded.
import { cleanup, effect, untracked } from "nsh";
import { chatKey } from "../../shell/api";
import { askedToShow } from "../../shell/find";
import { toast } from "../../ui";
import { type ChatView } from "./view";

/** What stays free above a match of find. */
const ABOVE = 96;
const ABOVE_QUOTE = 120;
/** How long a quote stays marked. */
const MARKED = 2700;

/** Only the letters and digits: a quote has no Markdown signs, the answer has. */
const bare = (text: string) => text.replace(/\]\([^)\s]*\)/g, "]").replace(/[^\p{L}\p{N}]+/gu, "");

/** Follows what the chat is asked to show. */
export function jumps(view: ChatView) {
  let loaded: string | null = null;
  let timer: number | null = null;
  const unmark = () => {
    if (timer !== null) clearTimeout(timer);
    timer = null;
  };
  cleanup(unmark);
  effect(() => {
    const target = view.wanted();
    const now = view.state();
    if (!target || !now.loaded || now.loadingEarlier) return;
    const { item, quote } = target;
    const row = untracked(() => view.feed.reveal(item));
    if (!row && now.hasEarlier && loaded !== item) {
      loaded = item;
      return view.feed.loadBackTo(item);
    }
    loaded = null;
    view.wanted.set(null);
    if (!row) {
      if (quote === undefined) return;
      if (now.hasEarlier) toast({ type: "error", title: "Could not load the cited response", description: "Load earlier turns, then click the citation to try again. Your saved quote is unchanged." });
      else toast({ type: "error", title: "The cited response is unavailable", description: "It may have been removed. The selected text is still saved in your citation." });
      return;
    }
    // Long ones are cut, and what is looked for may be below the cut.
    view.kept(`message:${item}`, false).set(true);
    view.kept(`plan:${item}`, false).set(true);
    view.goTo(row, { above: quote === undefined ? ABOVE : ABOVE_QUOTE, animated: quote !== undefined });
    if (quote === undefined) return;
    if (!bare(untracked(() => view.feed.text(item)) ?? "").includes(bare(quote))) {
      toast({ type: "warning", title: "The quoted text has changed", description: "Showing the source response. The saved quote is unchanged." });
      return;
    }
    if (untracked(view.finding)) return;
    unmark();
    view.found.set({ query: quote, item, occurrence: 0 });
    timer = setTimeout(() => {
      timer = null;
      if (!untracked(view.finding)) view.found.set(null);
    }, MARKED);
  });
  effect(() => {
    const asked = askedToShow();
    if (!asked || !view.chat || chatKey(asked.chat) !== chatKey(view.chat)) return;
    askedToShow.set(null);
    view.wanted.set({ item: asked.message, quote: asked.quote });
  });
}
