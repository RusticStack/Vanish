// The folder of a chat is gone: it needs another one, or goes on without.
import { effect, signal, Text, untracked, View } from "nsh";
import type { ChatMissingFolder } from "vanish-native";
import { attempt, confirm } from "../../shell/api";
import { FolderDialog } from "../../shell/pick-folder";
import { Button, Icon, toast } from "../../ui";
import type { ChatView } from "./view";

/** The folder that holds another, with the separator at its end. */
const above = (path: string) => path.replace(/[^\\/]*[\\/]?$/, "");

export function MissingFolder(props: { view: ChatView; folder: ChatMissingFolder }) {
  const { feed } = untracked(() => props.view);
  const isThere = signal(false);
  const checking = signal(false);
  const choosing = signal(false);
  const check = async () => {
    checking.set(true);
    // Without an answer the word of the last turn stands.
    const found = await feed.findsFolder(untracked(() => props.folder.path)).catch(() => false);
    isThere.set(found);
    checking.set(false);
  };
  // Looked for again after each turn that did not find it.
  effect(() => {
    props.folder.path;
    props.view.state().turnOf;
    untracked(() => void check());
  });
  const change = async (path: string | null) => {
    await feed.changeFolder(path, untracked(() => props.folder.ofProject));
    toast({ type: "success", title: "Thread workspace updated" });
  };
  const leave = async () => {
    const agreed = await confirm({
      title: "Continue without project",
      description: "This thread will continue in an empty folder. Its conversation stays here.",
      confirmLabel: "Continue",
    });
    if (agreed) await attempt("Could not change the workspace", change(null));
  };
  return (
    <If when={!isThere()}>
      <View class="my-3 flex-row items-start gap-2 rounded-xl border border-warning/32 bg-warning/8 px-3 py-2" role="alert">
        <View class="h-4 justify-center"><Icon name="folder-x" size="sm" tone="warning" /></View>
        <View class="min-w-0 flex-1 gap-1">
          <Text class="text-xs font-medium text-foreground">Workspace folder missing</Text>
          <View selectable><Text class="font-mono text-xs text-muted-foreground">{props.folder.path}</Text></View>
          <View class="flex-row flex-wrap gap-1.5 pt-1">
            <If when={props.folder.canMove}>
              <Button size="xs" label={props.folder.ofProject ? "Change project folder" : "Choose folder"} onPress={() => choosing.set(true)} />
            </If>
            <If when={props.folder.canMove && props.folder.canLeave}>
              <Button size="xs" variant="outline" label="Continue without project" onPress={() => void leave()} />
            </If>
            <Button size="xs" variant="ghost" label={checking() ? "Checking…" : "Check again"} disabled={checking()} onPress={() => void check()} />
          </View>
        </View>
      </View>
      <If when={choosing() ? props.view.chat : null}>
        {(chat) => (
          <FolderDialog
            server={chat().server}
            title={props.folder.ofProject ? "Change project folder" : "Choose folder"}
            description="The conversation stays with the thread."
            action={props.folder.ofProject ? "Change folder" : "Choose folder"}
            start={above(props.folder.path)}
            onChoose={change}
            onClose={() => choosing.set(false)}
          />
        )}
      </If>
    </If>
  );
}
