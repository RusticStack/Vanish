// The keys a phone's keyboard does not have, at the end of a terminal: over the keyboard, and there
// without it too. While something is selected they make way for what is done with it.
import { keyboardFrame, Keyboard, Scroll, Text, untracked, View } from "nsh";
import { Button as Press } from "nsh/base";
import { Haptics } from "nsh/mobile";
import type { TerminalHeld, TerminalViewRef } from "vanish-native";
import { Button, cx, Icon, type IconName } from "../../ui";

const REPEAT_AFTER = 400;
const REPEAT_EVERY = 60;

interface Key {
  /** What the button shows, and is called when it shows a picture. */
  label: string;
  icon?: IconName;
  /** A key by its name, or text. */
  key?: string;
  text?: string;
  /** Goes on while it is held. */
  repeat?: boolean;
}

const KEYS: readonly Key[] = [
  { label: "Up", icon: "arrow-up", key: "up", repeat: true },
  { label: "Down", icon: "arrow-down", key: "down", repeat: true },
  { label: "Left", icon: "arrow-left", key: "left", repeat: true },
  { label: "Right", icon: "arrow-right", key: "right", repeat: true },
  { label: "esc", key: "escape" },
];
const MORE: readonly Key[] = [
  { label: "tab", key: "tab" },
  { label: "~", text: "~" },
  { label: "|", text: "|" },
  { label: "/", text: "/" },
  { label: "-", text: "-" },
];

function Cap(props: { label: string; icon?: IconName; held?: boolean; onDown?: () => void; onUp?: () => void; onPress?: () => void }) {
  return (
    <Press
      class={cx("h-12 min-w-11 items-center justify-center rounded-lg px-2.5 active:bg-accent", props.held && "bg-primary active:bg-primary")}
      focusable={false}
      role="button"
      selected={props.held}
      accessibilityLabel={props.label}
      onPressDown={() => props.onDown?.()}
      onPressUp={() => props.onUp?.()}
      onPress={() => {
        Haptics.selection();
        props.onPress?.();
      }}
    >
      <If when={props.icon} else={<Text class={cx("font-mono text-sm", props.held ? "text-primary-foreground" : "text-foreground")}>{props.label}</Text>}>
        {(icon) => <Icon name={icon()} tone="foreground" />}
      </If>
    </Press>
  );
}

export function KeyRow(props: {
  view: TerminalViewRef | null;
  held: TerminalHeld;
  selected: boolean;
  onHold: (held: TerminalHeld) => void;
  onAddToChat: () => void;
}) {
  let repeating: ReturnType<typeof setTimeout> | undefined;
  const stop = () => clearTimeout(repeating);
  const send = (key: Key) => {
    const view = untracked(() => props.view);
    if (key.key) view?.pressKey(key.key);
    else if (key.text) view?.typeText(key.text);
  };
  const down = (key: Key) => {
    if (!key.repeat) return;
    const again = () => {
      send(key);
      repeating = setTimeout(again, REPEAT_EVERY);
    };
    stop();
    repeating = setTimeout(again, REPEAT_AFTER);
  };
  const caps = (keys: readonly Key[]) =>
    keys.map((key) => <Cap label={key.label} icon={key.icon} onDown={() => down(key)} onUp={stop} onPress={() => send(key)} />);
  const typing = () => keyboardFrame().height > 0;
  return (
    <View class="h-12 flex-row items-center border-t border-border bg-card">
      <If
        when={props.selected}
        else={
          <>
            <Scroll horizontal keyboardShouldPersistTaps="handled" scrollbar={false} class="min-w-0 flex-1" contentClass="flex-row items-center px-1" role="toolbar" accessibilityLabel="Terminal keys">
              {caps(KEYS)}
              <Cap label="ctrl" held={props.held.ctrl} onPress={() => props.onHold({ ...untracked(() => props.held), ctrl: !untracked(() => props.held.ctrl) })} />
              <Cap label="alt" held={props.held.alt} onPress={() => props.onHold({ ...untracked(() => props.held), alt: !untracked(() => props.held.alt) })} />
              {caps(MORE)}
            </Scroll>
            <View class="h-6 w-px bg-border" />
            <Cap label="Paste" icon="clipboard" onPress={() => props.view?.paste()} />
            <Cap label={typing() ? "Hide the keyboard" : "Show the keyboard"} icon={typing() ? "chevron-down" : "keyboard"} onPress={() => (untracked(typing) ? Keyboard.dismiss() : props.view?.focus())} />
          </>
        }
      >
        <View class="flex-1 flex-row items-center gap-1 px-2">
          <Button variant="ghost" size="sm" icon="copy" label="Copy" onPress={() => props.view?.copy()} />
          <Button variant="ghost" size="sm" icon="message-square-plus" label="Add to chat" onPress={() => props.onAddToChat()} />
          <Button variant="ghost" size="sm" label="All" accessibilityLabel="Select all" onPress={() => props.view?.selectAll()} />
          <View class="flex-1" />
          <Button variant="ghost" size="icon-sm" icon="x" accessibilityLabel="Clear the selection" onPress={() => props.view?.deselect()} />
        </View>
      </If>
    </View>
  );
}
