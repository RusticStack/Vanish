// What floats over the rows: errors at the top, the way back to the end, and the strip of turns.
import { cleanup, computed, effect, reduceMotion, signal, Text, View } from "nsh";
import type { ChatMark } from "vanish-native";
import { Button, cx, focusRing, Icon, press, tooltip } from "../../ui";
import type { Position } from "./Timeline";
import { once, type ChatView } from "./view";

// Left for less than this, the end shows no button.
const DELAY = 150;

export function ToEnd(props: { position: Position }) {
  const shown = signal(false);
  effect(() => {
    if (!props.position.away()) {
      shown.set(false);
      return;
    }
    const timer = setTimeout(() => shown.set(true), DELAY);
    return () => clearTimeout(timer);
  });
  return (
    <If when={shown()}>
      <View class="pointer-events-box-none absolute inset-x-0 bottom-2 items-center">
        <View
          role="button"
          focusable={false}
          accessibilityLabel="Scroll to end"
          class={cx("h-6 select-none flex-row items-center gap-1.5 rounded-full border border-border bg-popover px-2 shadow-sm hover:border-foreground/20", press)}
          onPress={props.position.toEnd}
        >
          <Icon name="chevron-down" size="sm" />
          <Text class="text-xs font-medium text-foreground">Scroll to end</Text>
        </View>
      </View>
    </If>
  );
}

/** The error of the last action here, else the one of the agent's session. */
export function ErrorBanner(props: { view: ChatView }) {
  const hidden = props.view.kept<string | null>("hidden-error", null);
  const session = () => {
    const error = props.view.state().sessionError ?? null;
    return error === hidden() ? null : error;
  };
  const text = () => props.view.error() ?? session();
  const dismiss = () => {
    if (props.view.error() !== null) props.view.error.set(null);
    else hidden.set(session());
  };
  return (
    <If when={text()}>
      {(said) => (
        <View class="pointer-events-box-none absolute inset-x-4 top-3 items-center">
          <View class="max-w-192 flex-row items-start gap-2 rounded-xl border border-destructive/32 bg-popover px-3.5 py-3 shadow-sm" role="alert">
            <View class="h-5 justify-center">
              <Icon name="circle-alert" tone="destructive" />
            </View>
            <Text class="min-w-0 shrink text-sm text-destructive-foreground">{said()}</Text>
            <Button variant="ghost-muted" size="icon-xs" icon="x" class="-my-0.5" accessibilityLabel="Dismiss error" onPress={dismiss} />
          </View>
        </View>
      )}
    </If>
  );
}

const STEP = 8;

/** The strip of the user's messages at the left edge. */
export function Minimap(props: { view: ChatView; position: Position; room: number }) {
  const marks = computed(() => props.view.marks());
  const pointed = signal<number | null>(null);
  const height = signal(0);
  // More messages than fit share strips.
  const share = () => Math.max(1, Math.ceil((marks().length * 5) / Math.max(64, height() - 236)));
  const strips = computed(() => marks().filter((_, at) => at % share() === 0));
  const current = computed(() => {
    const first = props.position.first();
    if (first === null) return 0;
    const order = props.view.rows.keys();
    const at = order.indexOf(first);
    let found = 0;
    marks().forEach((mark, index) => {
      if (order.indexOf(mark.key) <= at) found = index;
    });
    return found;
  });
  const shown = () => pointed() ?? null;
  const card = (): ChatMark | null => (shown() === null ? null : (marks()[shown()!] ?? null));
  const go = (index: number) => {
    const mark = marks()[Math.max(0, Math.min(marks().length - 1, index))];
    if (mark) props.view.goTo(mark.key);
  };
  return (
    <If when={marks().length > 1 && props.room >= 48}>
      <View class="pointer-events-box-none absolute bottom-0 left-0 top-0 w-12 justify-center" onLayout={(event) => height.set(event.bounds.size.height)}>
        <View
          role="button"
          class={cx("ml-2 w-10 rounded-md py-1", focusRing)}
          accessibilityLabel={`Jump to message: ${marks()[current()]?.text || "User message"}`}
          onMouseLeave={() => pointed.set(null)}
          onKeyDown={(event) => {
            const at = pointed() ?? current();
            const next = { ArrowUp: at - 1, ArrowDown: at + 1, Home: 0, End: marks().length - 1 }[event.key];
            if (next !== undefined) pointed.set(Math.max(0, Math.min(marks().length - 1, next)));
            else if (event.key === "Escape") pointed.set(null);
          }}
          onPress={() => go(pointed() ?? current())}
        >
          <Each of={strips()} key={(mark) => mark.key}>
            {(_, at) => {
              const index = () => at() * share();
              const near = () => (pointed() === null ? 9 : Math.abs(pointed()! - index()) / share());
              return (
                <View class="justify-center" style={{ height: STEP }} onMouseEnter={() => pointed.set(index())}>
                  <View
                    class={cx(
                      "h-0.5 w-6 origin-left rounded-full transition-[transform,background-color] duration-150 motion-reduce:transition-none",
                      near() < 1 ? "bg-muted-foreground/60" : current() >= index() && current() < index() + share() ? "bg-foreground/55" : "bg-muted-foreground/25",
                    )}
                    style={{ transform: [{ scaleX: near() < 1 ? 1 : near() < 2 ? 0.667 : near() < 3 ? 0.417 : 0.333 }] }}
                  />
                </View>
              );
            }}
          </Each>
        </View>
        <If when={card()}>
          {(mark) => (
            <View class="pointer-events-none absolute left-12 w-80 gap-1 rounded-xl border border-border bg-popover p-3 shadow-lg">
              <Text class="truncate text-sm font-medium text-popover-foreground">{mark().text || "User message"}</Text>
              <If when={mark().answer}>{(answer) => <Text class="line-clamp-3 text-sm text-muted-foreground">{answer()}</Text>}</If>
            </View>
          )}
        </If>
      </View>
    </If>
  );
}
