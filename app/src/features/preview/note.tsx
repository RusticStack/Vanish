// A note for the agent about the page: the marks are made on the page itself, the words and the
// styles to try are written here. The note waits in the composer with a picture of its marks.
import { signal, Text, View } from "nsh";
import type { BrowserNote, BrowserNoteMarks, BrowserNoteTool, BrowserShot } from "vanish-native";
import { contextId, contextLimits, draftKey, offerFiles, putContext } from "../../shell/api";
import { Button, focusKeys, Input, ScrollArea, type IconName } from "../../ui";
import type { Page } from "./stage";
import type { Home } from "./state";

const tools: readonly { tool: BrowserNoteTool; icon: IconName; label: string; keys: string }[] = [
  { tool: "select", icon: "mouse-pointer-2", label: "Select elements", keys: "v" },
  { tool: "region", icon: "scan", label: "Mark a region", keys: "r" },
  { tool: "draw", icon: "pencil", label: "Draw", keys: "d" },
  { tool: "erase", icon: "eraser", label: "Erase a mark", keys: "e" },
];

// `px` is what a bare number means.
const styles: readonly { property: string; label: string; px?: boolean }[] = [
  { property: "color", label: "Text color" },
  { property: "background-color", label: "Background" },
  { property: "font-size", label: "Font size", px: true },
  { property: "font-weight", label: "Font weight" },
  { property: "font-family", label: "Font" },
  { property: "line-height", label: "Line height" },
  { property: "opacity", label: "Opacity" },
  { property: "border-radius", label: "Radius", px: true },
  { property: "border-width", label: "Border width", px: true },
  { property: "border-color", label: "Border color" },
  { property: "width", label: "Width", px: true },
  { property: "height", label: "Height", px: true },
  { property: "padding", label: "Padding", px: true },
  { property: "margin", label: "Margin", px: true },
  { property: "gap", label: "Gap", px: true },
];

const draftOf = (home: Home) => draftKey({ chat: home.chat, server: home.server, projectId: home.project });

/** Gives a picture of the page to the draft of its chat. */
export const keepShot = (home: Home, shot: BrowserShot) => offerFiles(draftOf(home), [shot]);

/** Gives a finished note to the draft of its chat, or sends it with what the draft has. */
export function keepNote(home: Home, note: BrowserNote, words: string, send: boolean) {
  const key = draftOf(home);
  const comment = words.trim().slice(0, contextLimits.pageNote);
  const label = (comment || note.pageTitle || "Note on a page").replace(/\s+/g, " ").slice(0, contextLimits.label);
  putContext(key, { kind: "preview-annotation", id: contextId(), label, pageUrl: note.pageUrl, pageTitle: note.pageTitle ?? null, comment, targetSummary: note.summary, details: note.details });
  if (note.picture || send) offerFiles(key, note.picture ? [{ name: "browser-note.png", bytes: note.picture }] : [], send);
}

const several = (count: number, name: string) => (count === 0 ? [] : [`${count} ${name}${count === 1 ? "" : "s"}`]);

/** One style of the marked elements. What is typed counts on Enter or when the field is left. */
function StyleField(props: { label: string; value: string; px?: boolean; onChange: (value: string) => void }) {
  const typed = signal<string | null>(null);
  const commit = () => {
    const text = typed()?.trim();
    typed.set(null);
    if (text && text !== props.value) props.onChange(props.px && /^-?[\d.]+$/.test(text) ? `${text}px` : text);
  };
  return (
    <View class="flex-row items-center gap-2">
      <Text class="w-24 text-xs text-muted-foreground">{props.label}</Text>
      <Input
        class="min-w-0 flex-1"
        size="compact"
        accessibilityLabel={props.label}
        keepsFocus
        value={typed() ?? props.value}
        onChange={typed.set}
        onSubmit={commit}
        onBlur={commit}
        onKeyDown={(key) => {
          if (key === "Escape") typed.set(null);
        }}
      />
    </View>
  );
}

export function NoteBar(props: { page: Page; marks: BrowserNoteMarks; words: string; onWords: (words: string) => void; onDone: (send: boolean) => void }) {
  const styling = signal(false);
  const count = () => props.marks.elements + props.marks.regions + props.marks.strokes;
  const summary = () => {
    const { first, elements, regions, strokes } = props.marks;
    const parts = [...(elements === 1 && first ? [first] : several(elements, "element")), ...several(regions, "region"), ...several(strokes, "drawing")];
    return parts.join(", ") || "Mark what the note is about";
  };
  const value = (property: string) => props.marks.style.find((style) => style.property === property)?.value ?? "";
  const done = (send: boolean) => {
    if (count() > 0) props.onDone(send);
  };
  const keys = focusKeys({ "mod+enter": () => done(false), "mod+shift+enter": () => done(true), escape: () => props.page.view()?.note(null) });
  return (
    <View class="gap-2 border-t border-border p-2" role="group" accessibilityLabel="Note about the page" {...keys}>
      <View class="flex-row items-center gap-1">
        {tools.map(({ tool, icon, label, keys }) => (
          <Button variant="ghost" size="icon-xs" icon={icon} accessibilityLabel={label} hint={label} keys={keys} selected={props.marks.tool === tool} onPress={() => props.page.view()?.note(tool)} />
        ))}
        <Text class="min-w-0 flex-1 truncate px-1 text-xs text-muted-foreground" accessibilityLiveRegion="polite">
          {summary()}
        </Text>
        <Button variant="ghost" size="xs" icon="sliders-horizontal" label="Styles" hint="Try other styles on the marked elements" disabled={props.marks.elements === 0} expanded={styling() && props.marks.elements > 0} onPress={() => styling.update((open) => !open)} />
      </View>
      <If when={styling() && props.marks.elements > 0}>
        <View style={{ maxHeight: 168 }}>
          <ScrollArea class="shrink" contentClass="gap-1 pr-2">
            {styles.map(({ property, label, px }) => (
              <StyleField label={label} px={px} value={value(property)} onChange={(value) => props.page.view()?.noteStyle(property, value)} />
            ))}
          </ScrollArea>
        </View>
      </If>
      <Input multiline accessibilityLabel="Note" placeholder="What should change?" value={props.words} onChange={props.onWords} />
      <View class="flex-row items-center justify-end gap-1">
        <Button variant="ghost-muted" size="xs" label="Cancel" onPress={() => props.page.view()?.note(null)} />
        <Button variant="ghost" size="xs" label="Send now" hint="Send it with what the message has so far" keys="mod+shift+enter" disabled={count() === 0} onPress={() => done(true)} />
        <Button size="xs" label="Add to message" hint="Add to message" keys="mod+enter" disabled={count() === 0} onPress={() => done(false)} />
      </View>
    </View>
  );
}
