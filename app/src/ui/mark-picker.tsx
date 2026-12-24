import { computed, signal, Text, View, type JSX } from "nsh";
import { Button as Press } from "nsh/base";
import { monogram, ProjectIcon, projectColors, type ProjectMark } from "./avatar";
import { cx, focusRing } from "./cx";
import { Icon } from "./icon";
import { Field, Input, SearchInput } from "./input";
import { emojis, symbols } from "./marks";
import { ScrollArea } from "./scroll";
import { Tabs } from "./tabs";

type Kind = ProjectMark["kind"];

/** Where choosing starts for what has no mark yet. */
export const firstMark: ProjectMark = { kind: "lucide", value: "folder-code", color: "blue" };

const kinds: { value: Kind; label: string }[] = [
  { value: "lucide", label: "Symbol" },
  { value: "emoji", label: "Emoji" },
  { value: "monogram", label: "Letters" },
];
const MORE = "more";

const words = (name: string) => name.replace(/-\d$/, "").split("-").join(" ");
const swatches: Record<string, string> = Object.fromEntries(projectColors.map((color) => [color, `bg-${color}-400`]));

function Tile(props: { label: string; on: boolean; onPress: () => void; children: JSX.Element }) {
  return (
    <Press class={cx("size-9 items-center justify-center rounded-md hover:bg-accent", props.on && "bg-accent", focusRing)} accessibilityLabel={props.label} selected={props.on} onPress={props.onPress}>
      {props.children}
    </Press>
  );
}

function Symbols(props: { value: string; onChange: (name: string) => void }) {
  const query = signal("");
  const found = computed(() => {
    const parts = query().toLowerCase().split(/\s+/).filter(Boolean);
    return symbols.map((group) => ({ ...group, names: group.names.filter((name) => parts.every((part) => `${name} ${group.title.toLowerCase()}`.includes(part))) })).filter((group) => group.names.length > 0);
  });
  return (
    <View class="gap-2">
      <SearchInput accessibilityLabel="Search symbols" placeholder="Search symbols" value={query()} onChange={query.set} />
      <ScrollArea class="h-56" contentClass="gap-2 pb-1">
        <If when={found().length === 0}><Text class="py-6 text-center text-sm text-muted-foreground">No symbol has this name.</Text></If>
        <Each of={found()} key={(group) => group.title}>
          {(group) => (
            <View class="gap-1" role="group" accessibilityLabel={group().title}>
              <Text class="px-1 text-xs text-muted-foreground">{group().title}</Text>
              <View class="flex-row flex-wrap gap-0.5">
                <Each of={group().names}>
                  {(name) => (
                    <Tile label={words(name())} on={props.value === name()} onPress={() => props.onChange(name())}>
                      <Icon name={name()} size="md" tone={props.value === name() ? "foreground" : "muted"} />
                    </Tile>
                  )}
                </Each>
              </View>
            </View>
          )}
        </Each>
      </ScrollArea>
    </View>
  );
}

function Emojis(props: { value: string; problem: string | null; onChange: (emoji: string) => void }) {
  return (
    <View class="gap-3">
      <ScrollArea class="h-44" contentClass="gap-2 pb-1">
        {emojis.map((group) => (
          <View class="gap-1" role="group" accessibilityLabel={group.title}>
            <Text class="px-1 text-xs text-muted-foreground">{group.title}</Text>
            <View class="flex-row flex-wrap gap-0.5">
              {group.entries.map((entry) => (
                <Tile label={entry.name} on={props.value === entry.emoji} onPress={() => props.onChange(entry.emoji)}>
                  <Text class="text-lg">{entry.emoji}</Text>
                </Tile>
              ))}
            </View>
          </View>
        ))}
      </ScrollArea>
      <Field label="Or any other emoji" error={props.problem ?? undefined}>
        <Input class="w-32" accessibilityLabel="Emoji" value={props.value} invalid={props.problem !== null} onChange={props.onChange} />
      </Field>
    </View>
  );
}

function Colors(props: { value: string | null | undefined; onChange: (color: string) => void }) {
  return (
    <View class="flex-row flex-wrap gap-1" role="group" accessibilityLabel="Color">
      {projectColors.map((color) => (
        <Press class={cx("size-7 items-center justify-center rounded-full", props.value === color ? "bg-accent" : "hover:bg-accent", focusRing)} accessibilityLabel={color} selected={props.value === color} onPress={() => props.onChange(color)}>
          <View class={cx("size-4 rounded-full", swatches[color])} />
        </Press>
      ))}
    </View>
  );
}

/**
 * Chooses a symbol, an emoji or letters for a project or a group, with what it looks like. `more` adds a tab
 * for something that is no mark, such as a picture file: `value` is null while that tab is open.
 */
export function MarkPicker(props: {
  /** Whose mark it is; its first letters are the start of "Letters". */
  name: string;
  value: ProjectMark | null;
  /** What is wrong with the typed emoji or letters. */
  problem: string | null;
  more?: { label: string; content: () => JSX.Element };
  onChange: (mark: ProjectMark | null) => void;
}) {
  // What each tab had last, so that a look at another one loses nothing.
  const last: Record<Kind, string> = { lucide: firstMark.value, emoji: "💻", monogram: monogram(props.name) };
  let color = props.value?.color ?? firstMark.color!;
  const mark = (kind: Kind, value: string): ProjectMark => ({ kind, value, color: kind === "emoji" ? null : color });
  const keep = () => {
    if (props.value) last[props.value.kind] = props.value.value;
  };
  const put = (value: string) => props.onChange(mark(props.value!.kind, value));
  const open = (tab: string) => {
    keep();
    props.onChange(tab === MORE ? null : mark(tab as Kind, last[tab as Kind]));
  };
  const kind = () => props.value?.kind;
  const value = () => props.value?.value ?? "";
  return (
    <View class="gap-4">
      <View class="flex-row items-center gap-3">
        <ProjectIcon name={props.name} mark={props.value} size="lg" />
        <Tabs variant="segmented" accessibilityLabel="Kind of icon" tabs={props.more ? [...kinds, { value: MORE, label: props.more.label }] : kinds} value={kind() ?? MORE} onChange={open} />
      </View>
      <If when={kind() === "lucide"}><Symbols value={value()} onChange={put} /></If>
      <If when={kind() === "emoji"}><Emojis value={value()} problem={props.problem} onChange={put} /></If>
      <If when={kind() === "monogram"}>
        <Field label="One or two letters" error={props.problem ?? undefined}>
          <Input class="w-32" accessibilityLabel="Letters" value={value()} invalid={props.problem !== null} onChange={put} />
        </Field>
      </If>
      <If when={!props.value && props.more}>{() => props.more!.content()}</If>
      <If when={kind() === "lucide" || kind() === "monogram"}>
        <Colors
          value={props.value?.color}
          onChange={(next) => {
            color = next;
            put(value());
          }}
        />
      </If>
    </View>
  );
}
