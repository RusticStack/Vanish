// Choosing what a project shows: a symbol, an emoji, letters, or a picture out of its folder.
import { computed, List, signal, Text, untracked, View, type JSX } from "nsh";
import { Button as Press } from "nsh/base";
import type { ChosenMark, MarkKind, PictureFile, ProjectInfo } from "vanish-native";
import { Button, cx, Dialog, Field, focusRing, Icon, Input, ProjectIcon, projectColors, ScrollArea, SearchInput, Tabs } from "../../../ui";
import { errorText } from "../asked";
import { FailedRow, LoadingRows } from "../servers";
import { settingsData } from "../source";
import { emojis, symbols } from "./symbols";
import type { At } from "./use";

type Way = MarkKind | "picture";
const ways: readonly { value: Way; label: string }[] = [
  { value: "lucide", label: "Symbol" },
  { value: "emoji", label: "Emoji" },
  { value: "monogram", label: "Letters" },
  { value: "picture", label: "Picture" },
];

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

function Pictures(props: { at: At; value: string | null; onChange: (path: string) => void }) {
  const query = signal("");
  const files = signal<readonly PictureFile[] | null>(null);
  const error = signal<string | null>(null);
  let turn = 0;
  let timer: number | null = null;
  const look = async () => {
    const mine = ++turn;
    try {
      const found = await settingsData().ProjectDetails.pictures(props.at.server, props.at.project, untracked(query));
      if (mine !== turn) return;
      files.set(found);
      error.set(null);
    } catch (reason) {
      if (mine === turn) error.set(errorText(reason));
    }
  };
  void look();
  return (
    <View class="gap-2">
      <SearchInput
        accessibilityLabel="Search pictures"
        placeholder="Search the pictures in the project"
        value={query()}
        onChange={(text) => {
          query.set(text);
          if (timer !== null) clearTimeout(timer);
          timer = setTimeout(() => void look(), 120);
        }}
      />
      <View class="h-56">
        <If when={error()}>{(text) => <FailedRow title="Could not read the project's files" error={text()} onRetry={() => void look()} />}</If>
        <If when={files()} else={<If when={error() === null}><LoadingRows rows={3} /></If>}>
          {(shown) => (
            <List each={shown()} keyExtractor={(file) => file.path} estimatedItemSize={40} class="min-h-0 flex-1" accessibilityLabel="Pictures" empty={() => <Text class="py-6 text-center text-sm text-muted-foreground">{query().trim() ? "No picture has this name." : "The project has no pictures."}</Text>}>
              {(file) => (
                <Press class={cx("min-h-10 flex-row items-center gap-2 rounded-md px-2 hover:bg-accent", props.value === file().path && "bg-accent", focusRing)} accessibilityLabel={file().path} selected={props.value === file().path} onPress={() => props.onChange(file().path)}>
                  <Icon name="file-image" />
                  <Text class="shrink-0 text-sm text-foreground">{file().name}</Text>
                  <Text class="min-w-0 flex-1 text-xs text-muted-foreground truncate">{file().path}</Text>
                </Press>
              )}
            </List>
          )}
        </If>
      </View>
    </View>
  );
}

export function IconDialog(props: { at: At; details: ProjectInfo; onClose: () => void }) {
  const data = settingsData().ProjectDetails;
  const now = props.details.mark ?? null;
  const way = signal<Way>(now?.kind ?? (props.details.file ? "picture" : "lucide"));
  const color = signal(now?.color ?? "blue");
  const chosen = signal<Record<Way, string>>({ lucide: "folder-code", emoji: "💻", monogram: props.details.title.slice(0, 2).toUpperCase(), picture: props.details.file ?? "", ...(now ? { [now.kind]: now.value } : {}) });
  const saving = signal(false);
  const failure = signal<string | null>(null);
  const value = () => chosen()[way()];
  const put = (text: string) => chosen.set({ ...chosen(), [way()]: text });
  const mark = (): ChosenMark | null => {
    const kind = way();
    return kind === "picture" ? null : { kind, value: value().trim(), color: kind === "emoji" ? null : color() };
  };
  const problem = () => {
    const kind = way();
    return kind === "picture" ? null : data.markProblem(kind, value());
  };
  const ready = () => value().trim() !== "" && problem() === null;
  const run = async (work: () => Promise<void>) => {
    if (untracked(saving)) return;
    saving.set(true);
    failure.set(null);
    try {
      await work();
      props.onClose();
    } catch (error) {
      failure.set(errorText(error));
      saving.set(false);
    }
  };
  const save = () => {
    const next = mark();
    return run(() => (next ? data.setMark(props.at.server, props.at.project, next) : data.setPicture(props.at.server, props.at.project, value())));
  };
  return (
    <Dialog
      open
      size="lg"
      onOpenChange={(open) => {
        if (!open) props.onClose();
      }}
      title="Project icon"
      description={`What ${props.details.title} shows in the sidebar and in lists.`}
      footer={
        <>
          <Button variant="outline" label="Automatic" hint="The picture the project brings along, or its letters" disabled={saving() || (now === null && !props.details.file)} onPress={() => void run(() => data.setMark(props.at.server, props.at.project, null))} />
          <View class="flex-1" />
          <Button variant="outline" label="Cancel" onPress={props.onClose} />
          <Button label="Save" loading={saving()} disabled={!ready()} onPress={() => void save()} />
        </>
      }
    >
      <View class="gap-4">
        <View class="flex-row items-center gap-3">
          <ProjectIcon name={props.details.title} mark={mark()} size="lg" />
          <Tabs variant="segmented" accessibilityLabel="Kind of icon" tabs={ways} value={way()} onChange={(next) => way.set(next as Way)} />
        </View>
        <If when={way() === "lucide"}><Symbols value={value()} onChange={put} /></If>
        <If when={way() === "emoji"}><Emojis value={value()} problem={problem()} onChange={put} /></If>
        <If when={way() === "monogram"}>
          <Field label="One or two letters" error={problem() ?? undefined}>
            <Input class="w-32" accessibilityLabel="Letters" value={value()} invalid={problem() !== null} onChange={put} />
          </Field>
        </If>
        <If when={way() === "picture"}><Pictures at={props.at} value={value()} onChange={put} /></If>
        <If when={way() === "lucide" || way() === "monogram"}><Colors value={color()} onChange={color.set} /></If>
        <If when={failure()}><Text class="text-sm text-destructive-foreground" accessibilityLiveRegion="polite">{`Not saved: ${failure()}`}</Text></If>
      </View>
    </Dialog>
  );
}
