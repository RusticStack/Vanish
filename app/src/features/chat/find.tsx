// Find in the open chat: the server searches all of it, also what is not loaded.
import { cleanup, effect, keymap, signal, Text, View, type InputRef } from "nsh";
import { chatKey, focusRegion } from "../../shell/api";
import { askedToFind } from "../../shell/find";
import { Button, cx, Input } from "../../ui";
import { TextButton } from "./parts";
import { once, type ChatView } from "./view";

const DELAY = 100;
/** The chat may go on changing for a moment. */
const AGAIN = 300;
const LONGEST = 200;
/** What stays free above a match. */
const ABOVE = 96;

type Status = "idle" | "searching" | "failed";
interface Place {
  item: string;
  occurrence: number;
}

export function Find(props: { view: ChatView; /** The first row in view. */ first: () => string | null; onClose: () => void }) {
  const view = props.view;
  const query = signal("");
  const status = signal<Status>("idle");
  const count = signal<{ total: number; at: number } | null>(null);
  const focused = signal(false);
  let input: InputRef | null = null;
  let asked = 0;

  // A match can be in turns that are not loaded: they are, up to it.
  const wanted = signal<string | null>(null);
  let loaded: string | null = null;
  effect(() => {
    const item = wanted();
    const now = view.state();
    if (!item || now.loadingEarlier) return;
    const row = once(() => view.feed.reveal(item));
    if (!row && now.hasEarlier && loaded !== item) {
      loaded = item;
      return view.feed.loadBackTo(item);
    }
    wanted.set(null);
    if (!row) return;
    // Long ones are cut, and the match may be below the cut.
    view.kept(`message:${item}`, false).set(true);
    view.kept(`plan:${item}`, false).set(true);
    view.goTo(row, { above: ABOVE, animated: false });
  });

  /** The match `step` after a place, or the first from what is in view. `stay` only counts again. */
  const search = async (from: Place | null, step: number, stay = false) => {
    const text = once(query).trim();
    const mine = ++asked;
    if (!text) {
      status.set("idle");
      count.set(null);
      view.found.set(null);
      return;
    }
    status.set("searching");
    try {
      const hit = await view.feed.find(text, from?.item ?? null, from?.occurrence ?? 0, step, from ? null : once(props.first));
      if (mine !== asked) return;
      status.set("idle");
      count.set({ total: hit.total, at: hit.index });
      view.found.set({ query: text, item: hit.item ?? "", occurrence: hit.occurrence });
      if (hit.item && !stay) wanted.set(hit.item);
    } catch {
      if (mine === asked) status.set("failed");
    }
  };
  const here = (): Place | null => {
    const now = once(view.found);
    return now?.item ? now : null;
  };
  const next = () => void search(here(), 1);
  const previous = () => void search(here(), -1);

  let timer: number | null = null;
  const later = (run: () => void, ms: number) => {
    if (timer !== null) clearTimeout(timer);
    timer = setTimeout(() => {
      timer = null;
      run();
    }, ms);
  };
  const typed = (text: string) => {
    query.set(text.slice(0, LONGEST));
    later(() => void search(null, 0), DELAY);
  };
  let known = once(view.rows.keys);
  effect(() => {
    const keys = view.rows.keys();
    if (keys === known) return;
    known = keys;
    if (once(view.found) && timer === null) later(() => void search(here(), 0, true), AGAIN);
  });

  const close = () => {
    props.onClose();
    if (!view.embedded) focusRegion("composer");
  };
  cleanup(() => {
    if (timer !== null) clearTimeout(timer);
    asked += 1;
    view.found.set(null);
  });
  keymap.bind("mod+g", next, { when: "always" });
  keymap.bind("mod+shift+g", previous, { when: "always" });
  keymap.bind("escape", close, { when: "always" });
  effect(() => {
    if (focused()) cleanup(keymap.bind("shift+enter", previous, { when: "always", repeat: true }));
  });
  // Asked for again, it starts anew from what is in view now.
  let times = once(view.refind);
  effect(() => {
    const again = view.refind() !== times;
    times = view.refind();
    input?.focus();
    if (!again) return;
    input?.setSelection(0, once(query).length);
    void search(null, 0);
  });
  // The search over all chats found this one by its messages.
  effect(() => {
    const wish = askedToFind();
    if (!wish || !view.chat || chatKey(wish.chat) !== chatKey(view.chat)) return;
    askedToFind.set(null);
    query.set(wish.query.slice(0, LONGEST));
    void search(wish.message ? { item: wish.message, occurrence: 0 } : null, 0);
  });

  const none = () => count()?.total === 0;
  const text = () => {
    if (status() === "failed") return "Search failed";
    const now = count();
    if (!now) return status() === "searching" ? "Searching…" : "";
    return now.total === 0 ? "0/0" : `${now.at + 1}/${now.total}`;
  };
  return (
    <View class="pointer-events-box-none absolute inset-x-3 top-3 items-end">
      <View
        class={cx(
          "h-9 w-70 max-w-full select-none flex-row items-center gap-0.5 rounded-2xl border border-border bg-popover pr-1.5 shadow-lg",
          focused() && "border-foreground/20",
        )}
        role="search"
        accessibilityLabel="Find in thread"
        onFocusIn={() => focused.set(true)}
        onFocusOut={() => focused.set(false)}
      >
        <Input
          bare
          autoFocus
          keepsFocus
          class="min-w-0 flex-1"
          ref={(node) => (input = node)}
          placeholder="Find in thread"
          accessibilityLabel="Find in thread"
          value={query()}
          onChange={typed}
          onSubmit={next}
        />
        <Text class={cx("min-w-10 text-center text-xs tabular-nums", none() || status() === "failed" ? "text-destructive-foreground" : "text-muted-foreground")} accessibilityLiveRegion="polite">
          {text()}
        </Text>
        <If when={status() === "failed"}><TextButton class="text-xs font-medium" tone="foreground" label="Retry" onPress={() => void search(here(), 0)} /></If>
        <Button variant="ghost" size="icon-xs" icon="chevron-up" accessibilityLabel="Previous match" disabled={!count()?.total} onPress={previous} />
        <Button variant="ghost" size="icon-xs" icon="chevron-down" accessibilityLabel="Next match" disabled={!count()?.total} onPress={next} />
        <Button variant="ghost" size="icon-xs" icon="x" accessibilityLabel="Close find" onPress={close} />
      </View>
    </View>
  );
}
