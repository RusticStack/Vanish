// What other apps of the phone share to Vanish. It waits on the list until a chat is chosen and
// then stands in that chat's composer, not sent.
import { computed, effect, signal, Text, untracked, View } from "nsh";
import { Application } from "nsh/desktop";
import { draft, draftKey, offerFiles, setDraft, type Route } from "../../shell/api";
import { Button, Icon } from "../../ui";

interface Shared {
  text: string;
  paths: readonly string[];
}

const waiting = signal<Shared | null>(null);

/** A page shared by a browser is its address with the title as its subject. */
const written = (text: string, subject: string) => (subject && !text.includes(subject) ? `${subject}\n${text}` : text);

function draftOf(page: Route) {
  if (page.name === "chat") return draftKey({ chat: page.chat, server: page.chat.server, projectId: null });
  if (page.name === "draft") return draftKey({ chat: null, server: page.server, projectId: page.projectId });
  return null;
}

function give(key: string, { text, paths }: Shared) {
  if (text) setDraft(key, [untracked(() => draft(key)).trimEnd(), text].filter(Boolean).join("\n\n"));
  if (paths.length > 0) offerFiles(key, paths.map((path) => ({ path })));
}

/** One more thing that waits: files with a text come as two events. */
export const receive = (more: Partial<Shared>) =>
  waiting.update((now) => ({ text: [now?.text, more.text].filter(Boolean).join("\n"), paths: [...(now?.paths ?? []), ...(more.paths ?? [])] }));

/** `toChats` shows the list to choose from; `page` is the page on screen. */
export function useShared(page: () => Route, toChats: () => void) {
  const arrived = (more: Partial<Shared>) => {
    // First the list: the chat on screen was not chosen for it.
    toChats();
    receive(more);
  };
  Application.on("openText", ({ text, subject }) => arrived({ text: written(text, subject) }));
  Application.on("openFiles", ({ paths }) => arrived({ paths }));
  effect(() => {
    const what = waiting();
    const key = what && draftOf(page());
    if (!key) return;
    untracked(() => give(key, what));
    waiting.set(null);
  });
}

/** Over the list of chats while something waits for one. */
export function SharedBar() {
  const what = computed(() => {
    const now = waiting();
    if (!now) return null;
    const files = now.paths.length;
    if (files === 0) return { icon: "type" as const, label: now.text.trim().split("\n", 1)[0]! };
    return { icon: "paperclip" as const, label: files === 1 ? now.paths[0]!.split("/").at(-1)! : `${files} files` };
  });
  return (
    <If when={what()}>
      {(shown) => (
        <View class="mx-3 mt-3 flex-row items-center gap-3 rounded-2xl bg-secondary py-2 pl-4 pr-2" role="status">
          <Icon name={shown().icon} size="md" />
          <View class="min-w-0 flex-1">
            <Text class="text-base font-medium text-foreground">Choose a chat</Text>
            <Text class="truncate text-sm text-muted-foreground">{shown().label}</Text>
          </View>
          <Button variant="ghost" size="icon" icon="x" accessibilityLabel="Do not add it" onPress={() => waiting.set(null)} />
        </View>
      )}
    </If>
  );
}
