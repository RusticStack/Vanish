// What floats over the rows: errors at the top, the way back to the end, and the strip of turns.
import { Canvas, computed, effect, linkedSignal, signal, Text, token, View, type Accessor } from "nsh";
import type { ChatMark } from "vanish-native";
import { Button, cx, focusRing, Icon, onPhone, phone, press } from "../../ui";
import { TextButton } from "./parts";
import type { Position } from "./Timeline";
import type { Turns } from "./turns";
import type { ChatView } from "./view";

// Left for less than this, the end shows no button.
const DELAY = 150;

/** What waits for the user at the end. */
function waits(view: ChatView): string {
  const { needs, queued } = view.state();
  return [needs && (needs.agents ? "Subagent waiting" : "Side chat waiting"), queued > 0 && `${queued} queued`].filter(Boolean).join(" · ");
}

export function ToEnd(props: { view: ChatView; position: Position }) {
  const shown = linkedSignal(() => (props.position.away(), false));
  effect(() => {
    if (!props.position.away()) return;
    const timer = setTimeout(() => shown.set(true), DELAY);
    return () => clearTimeout(timer);
  });
  const more = computed(() => waits(props.view));
  return (
    <If when={shown()}>
      <View class="pointer-events-box-none absolute inset-x-0 bottom-2 items-center">
        <View
          role="button"
          focusable={false}
          accessibilityLabel={["Scroll to end", more()].filter(Boolean).join(", ")}
          class={cx("h-6 select-none flex-row items-center gap-1.5 rounded-full border border-border bg-popover px-2 shadow-sm hover:border-foreground/20", phone("h-10 px-3.5"), press)}
          hitSlop={onPhone() ? 4 : undefined}
          onPress={props.position.toEnd}
        >
          <Icon name="chevron-down" size="sm" />
          <Text class="text-xs font-medium text-foreground">Scroll to end</Text>
          <If when={more()}><Text class="text-xs font-medium text-muted-foreground">{`· ${more()}`}</Text></If>
        </View>
      </View>
    </If>
  );
}

/** The message of an error a service sent as JSON. */
function messageIn(text: string): string {
  try {
    const message = JSON.parse(text)?.error?.message;
    return typeof message === "string" && message.trim() ? message : text;
  } catch {
    return text;
  }
}

/** Longer texts are cut to three lines. */
const SHORT = 180;

/** What the agent failed at. Closed, it stays away until something else goes wrong. */
export function ErrorBanner(props: { view: ChatView }) {
  const closed = props.view.kept<string | null>("closed-error", null);
  // The text shown whole: the next one starts short again.
  const opened = signal<string | null>(null);
  const text = computed(() => {
    const said = props.view.state().problem ?? null;
    return said === closed() ? null : said;
  });
  return (
    <If when={text()}>
      {(said) => {
        const short = () => messageIn(said());
        const open = () => opened() === said();
        const folds = () => short() !== said() || said().length > SHORT || said().includes("\n");
        return (
          <View class="pointer-events-box-none absolute inset-x-4 top-3 items-center">
            <View class="max-w-192 flex-row items-start gap-2 rounded-xl border border-destructive/32 bg-popover px-3.5 py-3 shadow-sm" role="alert">
              <View class="h-5 justify-center">
                <Icon name="circle-alert" tone="destructive" />
              </View>
              <View class="min-w-0 shrink items-start gap-1">
                <View selectable>
                  <Text class={cx("text-sm text-destructive-foreground", folds() && !open() && "line-clamp-3")}>{open() ? said() : short()}</Text>
                </View>
                <If when={folds()}>
                  <TextButton class="text-sm" tone="muted" label={open() ? "Show less" : "Show full error"} onPress={() => opened.set(open() ? null : said())} />
                </If>
              </View>
              <Button variant="ghost-muted" size="icon-xs" icon="x" class="-my-0.5" accessibilityLabel="Dismiss error" onPress={() => closed.set(said())} />
            </View>
          </View>
        );
      }}
    </If>
  );
}

/** From strip to strip, and at least that much when there are many. */
const STEP = 8;
const LEAST = 5;
/** Room for the strips beside the column of messages: with less they come only under the pointer. */
const ROOM = 48;
/** The strips start this far from the edge, and reach at most this far. */
const LEFT = 32;
const REACH = 40;

function Turn(props: { to: "previous" | "next"; turn: number | null; shown: boolean; class: string; onPress: (turn: number) => void }) {
  return (
    <Button
      variant="ghost"
      size="icon-micro"
      icon={props.to === "previous" ? "chevron-up" : "chevron-down"}
      class={cx("absolute -left-1.5 transition-opacity duration-150 focus-visible:opacity-100 motion-reduce:transition-none", !props.shown && "opacity-0", props.class)}
      accessibilityLabel={props.to === "previous" ? "Previous turn" : "Next turn"}
      hint={props.to === "previous" ? "Previous turn" : "Next turn"}
      disabled={props.turn === null}
      onPress={() => props.onPress(props.turn!)}
    />
  );
}

/** The strip of the user's messages at the left edge. */
export function Minimap(props: { view: ChatView; turns: Turns; room: number }) {
  const marks: Accessor<readonly ChatMark[]> = props.view.marks;
  const count = () => marks().length;
  const pointed = signal<number | null>(null);
  const hovered = signal(false);
  const focused = signal(false);
  const height = signal(0);
  const card = signal(0);
  const beside = () => props.room >= ROOM;
  const wide = () => props.room >= LEFT + 14;
  const rail = () => Math.min((count() - 1) * STEP, Math.max(64, height() - 236));
  // More messages than fit share strips.
  const strips = computed(() => Math.min(count(), Math.max(2, Math.floor(rail() / LEAST) + 1)));
  const stripOf = (turn: number) => (strips() >= count() ? turn : Math.round((turn / (count() - 1)) * (strips() - 1)));
  const lit = computed(() => new Set(marks().flatMap((_, turn) => (props.turns.shows(turn) ? [stripOf(turn)] : []))));
  const turnAt = (y: number) => Math.round(Math.max(0, Math.min(1, y / rail())) * (count() - 1));
  const shown = (): ChatMark | null => (pointed() === null ? null : (marks()[pointed()!] ?? null));
  const top = () => (pointed()! / (count() - 1)) * rail();
  const go = (turn: number) => props.turns.go(turn);
  return (
    <If when={count() > 1}>
      <View
        class={cx("pointer-events-box-none absolute bottom-0 left-0 top-0 w-18 justify-center transition-opacity duration-150 motion-reduce:transition-none", !beside() && !hovered() && !focused() && "opacity-0")}
        onLayout={(event) => height.set(event.bounds.size.height)}
        onFocusIn={() => focused.set(true)}
        onFocusOut={() => {
          focused.set(false);
          pointed.set(null);
        }}
        onMouseEnter={() => hovered.set(true)}
        onMouseLeave={() => hovered.set(false)}
      >
        <View style={{ height: rail(), marginLeft: wide() ? LEFT : 0, width: Math.max(0, wide() ? Math.min(REACH, props.room - LEFT) : Math.min(8, props.room)) }}>
          <If when={wide()}><Turn to="previous" turn={props.turns.previous()} shown={hovered()} class="-top-6.5" onPress={go} /></If>
          <View
            role="button"
            class={cx("absolute inset-x-0 -bottom-1 -top-1 rounded-md", focusRing)}
            accessibilityLabel={`Jump to message: ${(shown() ?? marks()[props.turns.current() ?? 0])?.text || "User message"}`}
            onMouseMove={(event) => pointed.set(turnAt(event.position.y - 4))}
            onMouseLeave={() => pointed.set(null)}
            onKeyDown={(event) => {
              const at = pointed() ?? props.turns.current() ?? 0;
              const next = { ArrowUp: at - 1, ArrowDown: at + 1, Home: 0, End: count() - 1 }[event.key];
              if (next !== undefined) pointed.set(Math.max(0, Math.min(count() - 1, next)));
              else if (event.key === "Escape") pointed.set(null);
            }}
            onPress={() => go(pointed() ?? props.turns.current() ?? 0)}
          />
          <Canvas
            class="pointer-events-none absolute left-0 -top-px w-6"
            style={{ height: rail() + 2 }}
            accessibilityElementsHidden
            draw={(cx) => {
              const total = strips();
              const height = rail();
              const active = pointed() === null ? null : stripOf(pointed()!);
              const litSet = lit();
              const fg = token("foreground");
              const muted = token("muted-foreground");
              const step = total > 1 ? height / (total - 1) : 0;
              for (let at = 0; at < total; at++) {
                const near = active === null ? 9 : Math.abs(active - at);
                const scaleX = near === 0 ? 1 : near === 1 ? 0.667 : near === 2 ? 0.417 : 0.333;
                const litAt = litSet.has(at);
                cx.globalAlpha = near === 0 ? 0.6 : litAt ? 0.55 : 0.25;
                cx.fillStyle = near === 0 ? muted : litAt ? fg : muted;
                cx.beginPath();
                cx.roundRect(0, at * step, 24 * scaleX, 2, 1);
                cx.fill();
              }
            }}
          />
          <If when={wide()}><Turn to="next" turn={props.turns.next()} shown={hovered()} class="-bottom-6.5" onPress={go} /></If>
          <If when={shown()}>
            {(mark) => (
              <View
                class="pointer-events-none absolute left-14 w-80 gap-1 rounded-xl border border-border bg-popover p-3 shadow-lg"
                style={{ top: top() - card() / 2 }}
                onLayout={(event) => card.set(event.bounds.size.height)}
              >
                <Text class="truncate text-sm font-medium text-popover-foreground">{mark().text || "User message"}</Text>
                <If when={mark().answer}>{(answer) => <Text class="line-clamp-3 text-sm text-muted-foreground">{answer()}</Text>}</If>
              </View>
            )}
          </If>
        </View>
      </View>
    </If>
  );
}
