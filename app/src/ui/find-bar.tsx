import { computed, Text, View, type InputRef } from "nsh";
import { Button } from "./button";
import { popupSurface } from "./cx";
import { focusKeys } from "./focus-keys";
import type { IconName } from "./icon";
import { Input } from "./input";

export interface FindQuery {
  text: string;
  matchCase: boolean;
  word: boolean;
  regex: boolean;
}

export const emptyQuery: FindQuery = { text: "", matchCase: false, word: false, regex: false };

const toggles: { key: "matchCase" | "word" | "regex"; icon: IconName; label: string }[] = [
  { key: "matchCase", icon: "case-sensitive", label: "Match case" },
  { key: "word", icon: "whole-word", label: "Whole word" },
  { key: "regex", icon: "regex", label: "Regular expression" },
];

// How long after a press the focus may still leave because of it.
const PRESS = 300;

/** Looks for text in what one area shows. It floats at the area's top right. */
export function FindBar(props: {
  query: FindQuery;
  /** "3 of 12", "No results", or what is wrong with the expression. */
  result: string;
  invalid?: boolean;
  /** Without the choices of case, whole words and expressions. */
  plain?: boolean;
  placeholder?: string;
  /** With it there is a second row that replaces what was found. */
  replacement?: string;
  onReplacementChange?: (text: string) => void;
  onReplace?: () => void;
  onReplaceAll?: () => void;
  ref?: (input: InputRef) => void;
  onChange: (query: FindQuery) => void;
  onNext: () => void;
  onPrevious: () => void;
  onClose: () => void;
}) {
  // Not the text itself: the field would be made anew with every letter.
  const replacing = computed(() => props.replacement !== undefined);
  let field: InputRef | undefined;
  // A press on a button takes the focus out of the bar, and Escape and Enter with it: the field gets it back.
  let pressed = -PRESS;
  const keys = focusKeys(
    {
      enter: () => props.onNext(),
      "shift+enter": () => props.onPrevious(),
      "mod+g": () => props.onNext(),
      "mod+shift+g": () => props.onPrevious(),
      escape: () => props.onClose(),
    },
    { repeat: true },
  );
  return (
    <View class={`absolute right-4 top-2 z-10 w-90 max-w-full gap-1 p-1 ${popupSurface}`} role="search" accessibilityLabel="Find in this panel"
      onTouchStart={() => (pressed = performance.now())}
      onFocusIn={keys.onFocusIn}
      onFocusOut={() => {
        keys.onFocusOut();
        if (performance.now() - pressed < PRESS) requestAnimationFrame(() => field?.focus());
      }}
    >
      <View class="flex-row items-center gap-1">
        <Input
          ref={(input: InputRef) => {
            field = input;
            props.ref?.(input);
          }}
          size="compact"
          class="min-w-0 flex-1 pr-0.5"
          autoFocus
          accessibilityLabel="Find"
          placeholder={props.placeholder ?? "Search"}
          value={props.query.text}
          invalid={props.invalid}
          onChange={(text) => props.onChange({ ...props.query, text })}
          trailing={
            <If when={!props.plain}>
              <View class="flex-row">
                {toggles.map((toggle) => (
                  <Button
                    variant="ghost-muted"
                    size="icon-micro"
                    icon={toggle.icon}
                    selected={props.query[toggle.key]}
                    accessibilityLabel={toggle.label}
                    hint={toggle.label}
                    onPress={() => props.onChange({ ...props.query, [toggle.key]: !props.query[toggle.key] })}
                  />
                ))}
              </View>
            </If>
          }
        />
        <Text class="min-w-16 text-center text-xs text-muted-foreground" accessibilityLiveRegion="polite">
          {props.result}
        </Text>
        <Button variant="ghost" size="icon-xs" icon="arrow-up" accessibilityLabel="Previous match" hint="Previous match" keys="shift+enter" onPress={() => props.onPrevious()} />
        <Button variant="ghost" size="icon-xs" icon="arrow-down" accessibilityLabel="Next match" hint="Next match" keys="enter" onPress={() => props.onNext()} />
        <Button variant="ghost" size="icon-xs" icon="x" accessibilityLabel="Close search" hint="Close" keys="escape" onPress={() => props.onClose()} />
      </View>
      <If when={replacing()}>
        <View class="flex-row items-center gap-1">
          <Input
            size="compact"
            class="min-w-0 flex-1"
            accessibilityLabel="Replace with"
            placeholder="Replace"
            value={props.replacement ?? ""}
            onChange={(text) => props.onReplacementChange?.(text)}
          />
          <Button variant="ghost" size="xs" icon="replace" label="Replace" onPress={() => props.onReplace?.()} />
          <Button variant="ghost" size="xs" icon="replace-all" label="All" accessibilityLabel="Replace all" onPress={() => props.onReplaceAll?.()} />
        </View>
      </If>
    </View>
  );
}
