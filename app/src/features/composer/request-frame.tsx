// What the cards of the agent's requests share.
import { cleanup, effect, keymap, signal, Text, View, type JSX } from "nsh";
import { Button, cx, Icon, Kbd, onPhone, type ButtonVariant, type IconName } from "../../ui";
import { keyContext } from "../../shell/api";
import type { AgentRequest, Composing } from "./data";
import { hasKeys, type ComposerState } from "./state";

/** After an answer the next request takes no number key for this long: a second press of the
 *  same key was meant for the first. */
const SETTLE = 400;

export interface RequestCardProps {
  data: Composing;
  state: ComposerState;
  request: AgentRequest;
  /** An answer is on its way, or none can be given. */
  disabled: boolean;
  /** How a number key reads now: "1", or "alt+1" while the text field has the focus. None while
   *  another composer of the window has the keys. */
  keyFor: (index: number) => string | undefined;
  /** Folds the card away to read what is behind it. */
  onFold: () => void;
}

/** Runs `choose` for the keys 1 to 9 while no text is written anywhere, and with Alt in the
 *  message field. A digit typed into a terminal or another field never answers. */
export function useNumberKeys(data: Composing, count: () => number, choose: (index: number) => void) {
  const mine = hasKeys(data);
  effect(() => {
    const keys = mine() ? Math.min(9, count()) : 0;
    const inField = keyContext("composerFocus");
    if (keys === 0 || (!inField && ["editableFocus", "terminalFocus", "previewFocus", "modelPickerOpen"].some(keyContext))) return;
    const shown = Date.now();
    const press = (index: number) => () => {
      if (Date.now() - shown >= SETTLE) choose(index);
    };
    const bindings: Record<string, () => void> = {};
    for (let index = 0; index < keys; index++) bindings[`${inField ? "alt+" : ""}${index + 1}`] = press(index);
    cleanup(keymap.bind(bindings, inField ? { when: "always", overFocused: true } : { when: "notEditing" }));
  });
}

/** A button with its number key on it. */
export function KeyButton(props: {
  label: string;
  keys?: string;
  icon?: IconName;
  variant?: ButtonVariant;
  disabled?: boolean;
  hint?: string;
  onPress: () => void;
}) {
  return (
    // What is allowed must be read in full: it goes on in a second line.
    <Button size="sm" class={cx("min-w-0 max-w-full shrink", !onPhone() && "h-auto min-h-7 py-1")} variant={props.variant ?? "outline"} icon={props.icon} disabled={props.disabled} hint={props.hint} accessibilityLabel={props.label} onPress={props.onPress}>
      <Text class="min-w-0 shrink text-sm font-medium">{props.label}</Text>
      <If when={props.keys}><Kbd keys={props.keys} variant={props.variant === "default" ? "on-primary" : "default"} /></If>
    </Button>
  );
}

/** Narrower than this, the heading has no room for a note or for words on its buttons. */
const ROOMY = 420;

/** The frame every request sits in: attached to the composer below it. */
export function RequestFrame(props: {
  icon: IconName;
  title: string;
  note?: string | null;
  /** Buttons at the end of the heading. They have no words while it is `tight`. */
  actions?: (tight: () => boolean) => JSX.Element;
  onFold: () => void;
  children: JSX.Element;
  footer?: JSX.Element;
  problem?: string | null;
}) {
  // Read once: every read makes its buttons.
  const footer = props.footer;
  const tight = signal(false);
  const actions = props.actions?.(tight);
  // "1/2" stays beside the title.
  const below = () => tight() && (props.note?.length ?? 0) > 8;
  return (
    <View class="gap-2.5 px-3 pb-3 pt-2.5" onLayout={(event) => tight.set(event.bounds.size.width < ROOMY)}>
      <View class="min-h-6 flex-row items-center gap-2">
        <Icon name={props.icon} tone="warning" />
        <Text class="shrink truncate text-sm font-medium text-foreground" role="header">
          {props.title}
        </Text>
        <If when={!below() && props.note}><Text class="min-w-0 shrink truncate text-sm text-muted-foreground">{props.note}</Text></If>
        <View class="flex-1" />
        {actions}
        <Button variant="ghost-muted" size="icon-xs" icon="chevron-down" accessibilityLabel="Fold away" hint="Fold away" onPress={props.onFold} />
      </View>
      <If when={below() && props.note}><Text class="-mt-1.5 text-sm text-muted-foreground">{props.note}</Text></If>
      {props.children}
      <If when={props.problem}>
        <View class="flex-row items-center gap-1.5" role="alert">
          <Icon name="circle-alert" size="sm" tone="destructive" />
          <Text class="min-w-0 flex-1 text-xs text-destructive-foreground">{props.problem}</Text>
        </View>
      </If>
      <If when={footer}><View class="flex-row flex-wrap items-center gap-2">{footer}</View></If>
    </View>
  );
}
