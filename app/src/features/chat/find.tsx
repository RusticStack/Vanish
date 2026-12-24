// Find in the open chat: the server searches all of it, also what is not loaded.
import { cleanup, effect, keymap, signal, Text, View, type InputRef } from "nsh";
import { Button, cx, Input } from "../../ui";
import { TextButton } from "./parts";
import { once, type ChatView } from "./view";

const DELAY = 100;
const LONGEST = 200;

type Status = "idle" | "searching" | "failed";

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
  effect(() => {
    const item = wanted();
    if (!item) return;
    const now = view.state();
    if (now.loadingEarlier) return;
    const row = once(() => view.feed.reveal(item));
    if (!row && now.hasEarlier && now.earlierError == null) return view.feed.loadEarlier();
    wanted.set(null);
    if (row) view.goTo(row);
  });

  /** Looks for the query and shows a match: the first from what is in view, or one further on. */
  const search = async (step: number) => {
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
      const now = once(view.found);
      const from = now && step !== 0 ? { item: now.item, occurrence: now.occurrence } : null;
      const hit = await view.feed.find(text, from?.item ?? null, from?.occurrence ?? 0, step, from ? null : once(props.first));
      if (mine !== asked) return;
      status.set("idle");
      count.set({ total: hit.total, at: hit.index });
      if (!hit.item) {
        view.found.set({ query: text, item: "", occurrence: 0 });
        return;
      }
      view.found.set({ query: text, item: hit.item, occurrence: hit.occurrence });
      wanted.set(hit.item);
    } catch {
      if (mine === asked) status.set("failed");
    }
  };

  let timer: number | null = null;
  const typed = (text: string) => {
    query.set(text.slice(0, LONGEST));
    if (timer !== null) clearTimeout(timer);
    timer = setTimeout(() => void search(0), DELAY);
  };
  const close = () => props.onClose();
  cleanup(() => {
    if (timer !== null) clearTimeout(timer);
    asked += 1;
    view.found.set(null);
  });
  keymap.bind("mod+g", () => void search(1), { when: "always" });
  keymap.bind("mod+shift+g", () => void search(-1), { when: "always" });
  keymap.bind("escape", close, { when: "always" });
  effect(() => {
    view.refind();
    input?.focus();
  });

  const none = () => count()?.total === 0;
  const text = () => {
    if (status() === "failed") return "Search failed";
    const now = count();
    if (!now) return status() === "searching" ? "Searching…" : "";
    return now.total === 0 ? "0/0" : `${now.at + 1}/${now.total}`;
  };
  return (
    <View
      class={cx(
        "absolute right-3 top-3 h-9 w-70 max-w-full select-none flex-row items-center gap-0.5 rounded-2xl border border-border bg-popover pr-1.5 shadow-lg",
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
        class="min-w-0 flex-1"
        ref={(node) => (input = node)}
        placeholder="Find in thread"
        accessibilityLabel="Find in thread"
        value={query()}
        onChange={typed}
        onSubmit={() => void search(1)}
      />
      <Text class={cx("min-w-10 text-center text-xs tabular-nums", none() || status() === "failed" ? "text-destructive-foreground" : "text-muted-foreground")} accessibilityLiveRegion="polite">
        {text()}
      </Text>
      <If when={status() === "failed"}><TextButton class="text-xs font-medium" tone="foreground" label="Retry" onPress={() => void search(0)} /></If>
      <Button variant="ghost" size="icon-xs" icon="chevron-up" accessibilityLabel="Previous match" disabled={!count()?.total} onPress={() => void search(-1)} />
      <Button variant="ghost" size="icon-xs" icon="chevron-down" accessibilityLabel="Next match" disabled={!count()?.total} onPress={() => void search(1)} />
      <Button variant="ghost" size="icon-xs" icon="x" accessibilityLabel="Close find" onPress={close} />
    </View>
  );
}
