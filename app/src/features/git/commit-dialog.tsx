// The commit dialog: which files go in, and the message, which is written for you when left empty.
import { cleanup, List, signal, Text, untracked, View } from "nsh";
import { Button as Press } from "nsh/base";
import { CommitFiles, type CommitFile, type GitPlace } from "vanish-native";
import { diffColors, draft, liveList, setDraft } from "../../shell/api";
import { instanceState } from "../../shell/instance";
import { openFile } from "../../shell/files";
import { Button, Checkbox, CheckMark, cx, Dialog, Field, focusRing, Input, onPhone, phone, Spinner } from "../../ui";
import { messageKey, runNow } from "./actions";

const ROW = onPhone() ? 48 : 26;
/** Where a path's own name begins: a long path loses the end of its folders, never the name. */
const nameAt = (path: string) => path.lastIndexOf("/") + 1;

const Lines = (props: { insertions: number; deletions: number }) => (
  <View class="shrink-0 flex-row">
    <Text class={cx("font-mono text-xs", diffColors().added)}>{`+${props.insertions}`}</Text>
    <Text class="font-mono text-xs text-muted-foreground"> / </Text>
    <Text class={cx("font-mono text-xs", diffColors().deleted)}>{`-${props.deletions}`}</Text>
  </View>
);

export function CommitDialog(props: { place: GitPlace; folder: string | null; onClose: () => void }) {
  const place = untracked(() => props.place);
  const files = new CommitFiles(place);
  const { state, end } = instanceState({ onChange: (hear) => files.onState(hear), dispose: () => files.dispose() }, () => files.now());
  cleanup(end);
  const rows = liveList<CommitFile>(files);
  const editing = signal(false);
  const key = messageKey(place.server, untracked(() => props.folder));

  const cancel = () => {
    setDraft(key, "");
    files.clear();
    props.onClose();
  };
  const commit = (newBranch: boolean) => {
    const message = untracked(() => draft(key)).trim();
    props.onClose();
    void runNow(place, { action: "commit", message: message || null, newBranch, chosenFiles: true }, key);
  };
  const some = () => state().chosen > 0;
  const part = () => (state().error ? "error" : state().loading ? "loading" : state().total === 0 ? "none" : "files");
  const chat = place.thread ? { server: place.server, thread: place.thread } : null;
  const press = (file: CommitFile) => {
    if (untracked(editing)) files.toggle(file.path);
    else openFile(chat, place.folder || !chat ? `${untracked(() => props.folder)}/${file.path}` : file.path, { in: "dialog" });
  };

  return (
    <Dialog
      open
      size="lg"
      title="Commit changes"
      description="Review and confirm your commit. Leave the message blank to auto-generate one."
      onOpenChange={(open) => {
        if (!open) cancel();
      }}
      testID="commit-dialog"
      footer={
        <>
          <Button variant="outline" size="sm" label="Cancel" onPress={cancel} />
          <Button variant="outline" size="sm" label="Commit on new branch" disabled={!some()} onPress={() => commit(true)} />
          <Button size="sm" label="Commit" disabled={!some()} onPress={() => commit(false)} />
        </>
      }
    >
      <View class="gap-3 rounded-xl border border-border bg-muted p-3">
        <View class="flex-row items-center gap-3">
          <Text class="w-14 text-sm text-muted-foreground">Folder</Text>
          <Text class="min-w-0 flex-1 truncate text-sm text-foreground">{state().name}</Text>
        </View>
        <View class="flex-row items-center gap-3">
          <Text class="w-14 text-sm text-muted-foreground">Branch</Text>
          <Text class="min-w-0 flex-1 truncate text-sm text-foreground">{state().branch ?? "(detached HEAD)"}</Text>
          <If when={state().isDefault}>
            <Text class="shrink-0 text-xs text-warning-foreground">Default branch</Text>
          </If>
        </View>
        <View class="gap-1.5">
          <View class="min-h-6 flex-row items-center gap-2">
            <If when={editing() && state().total > 0}>
              <Checkbox accessibilityLabel="Include all files" checked={state().chosen === state().total} indeterminate={state().chosen > 0 && state().chosen < state().total} onChange={() => files.toggleAll()} />
            </If>
            <Text class="text-sm text-muted-foreground">Files</Text>
            <If when={!editing() && state().chosen < state().total}>
              <Text class="text-xs text-muted-foreground">{`(${state().chosen} of ${state().total})`}</Text>
            </If>
            <View class="flex-1" />
            <If when={state().total > 0}>
              <Button variant="ghost" size="xs" label={editing() ? "Done" : "Edit"} onPress={() => editing.update((on) => !on)} />
            </If>
          </View>
          <If when={part() === "error"}>
            <View class="flex-row items-center gap-3 rounded-lg border border-destructive/20 bg-destructive/5 px-3 py-2">
              <Text class="min-w-0 flex-1 text-xs text-destructive-foreground">{state().error ?? ""}</Text>
              <Button variant="outline" size="xs" label="Retry" onPress={() => files.retry()} />
            </View>
          </If>
          <If when={part() === "loading"}>
            <View class="py-2" accessible role="status" accessibilityLabel="Loading files">
              <Spinner size="sm" />
            </View>
          </If>
          <If when={part() === "none"}>
            <Text class="text-sm text-muted-foreground">none</Text>
          </If>
          <If when={part() === "files"}>
              <List keyboardShouldPersistTaps="handled" each={rows.keys()} keyExtractor={(path) => path} estimatedItemSize={ROW} style={{ height: Math.min(176, state().total * ROW + 8) }} class="rounded-lg border border-border bg-card" contentClass="p-1" accessibilityLabel="Files">
                {(path) => (
                  <If when={rows.row(path())}>
                    {(file) => (
                      <Press
                        class={cx("h-6.5 flex-row items-center gap-2 rounded-md px-2 hover:bg-accent/50", phone("h-12"), focusRing)}
                        role={editing() ? "checkbox" : "button"}
                        accessibilityState={editing() ? { checked: file().chosen } : undefined}
                        accessibilityLabel={editing() ? `Include ${path()}` : `Open ${path()}`}
                        onPress={() => press(file())}
                      >
                        <If when={editing()}>
                          <CheckMark checked={file().chosen} />
                        </If>
                        <View class="min-w-0 flex-1 flex-row">
                          <Text class="min-w-0 shrink truncate font-mono text-xs text-muted-foreground">{path().slice(0, nameAt(path()))}</Text>
                          <Text class={cx("shrink-0 font-mono text-xs", file().chosen ? "text-foreground" : "text-muted-foreground")}>{path().slice(nameAt(path()))}</Text>
                        </View>
                        <If when={file().chosen} else={<Text class="shrink-0 text-xs text-muted-foreground">Excluded</Text>}>
                          <Lines insertions={file().insertions} deletions={file().deletions} />
                        </If>
                      </Press>
                    )}
                  </If>
                )}
              </List>
              <View class="flex-row justify-end">
                <Lines insertions={state().insertions} deletions={state().deletions} />
              </View>
          </If>
        </View>
      </View>
      <Field label="Commit message (optional)">
        <Input multiline autoFocus accessibilityLabel="Commit message" placeholder="Leave empty to auto-generate" value={draft(key)} onChange={(text) => setDraft(key, text)} testID="commit-message" />
      </Field>
    </Dialog>
  );
}
