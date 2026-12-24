// Choosing what a project shows: a symbol, an emoji, letters, or a picture out of its folder.
import { List, signal, Text, untracked, View } from "nsh";
import { Button as Press } from "nsh/base";
import type { PictureFile, ProjectInfo } from "vanish-native";
import { Button, cx, Dialog, firstMark, focusRing, Icon, MarkPicker, SearchInput, type ProjectMark } from "../../../ui";
import { errorText } from "../asked";
import { FailedRow, LoadingRows } from "../servers";
import { settingsData } from "../source";
import { forAll, type At } from "./use";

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
            <List keyboardShouldPersistTaps="handled" each={shown()} keyExtractor={(file) => file.path} estimatedItemSize={40} class="min-h-0 flex-1" accessibilityLabel="Pictures" empty={() => <Text class="py-6 text-center text-sm text-muted-foreground">{query().trim() ? "No picture has this name." : "The project has no pictures."}</Text>}>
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

export function IconDialog(props: { at: At; checkouts: readonly At[]; name: string; details: ProjectInfo; onClose: () => void }) {
  const data = settingsData().ProjectDetails;
  const now = props.details.mark ?? null;
  const picture = signal(props.details.file ?? "");
  /** Null while a picture is chosen. */
  const mark = signal<ProjectMark | null>(now ?? (props.details.file ? null : firstMark));
  const saving = signal(false);
  const failure = signal<string | null>(null);
  const problem = () => {
    const chosen = mark();
    return chosen && data.markProblem(chosen.kind, chosen.value);
  };
  const ready = () => (mark() ? mark()!.value.trim() !== "" && problem() === null : picture() !== "");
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
    return run(() =>
      forAll(props.checkouts, ({ server, project }) => (next ? data.setMark(server, project, { ...next, value: next.value.trim() }) : data.setPicture(server, project, picture()))),
    );
  };
  const automatic = () => run(() => forAll(props.checkouts, ({ server, project }) => data.setMark(server, project, null)));
  return (
    <Dialog
      open
      size="lg"
      onOpenChange={(open) => {
        if (!open) props.onClose();
      }}
      title="Project icon"
      description={`What ${props.name} shows in the sidebar and in lists.`}
      footer={
        <>
          <Button variant="outline" label="Automatic" hint="The picture the project brings along, or its letters" disabled={saving() || (now === null && !props.details.file)} onPress={() => void automatic()} />
          <View class="flex-1" />
          <Button variant="outline" label="Cancel" onPress={props.onClose} />
          <Button label="Save" loading={saving()} disabled={!ready()} onPress={() => void save()} />
        </>
      }
    >
      <View class="gap-4">
        <MarkPicker name={props.name} value={mark()} problem={problem()} onChange={mark.set} more={{ label: "Picture", content: () => <Pictures at={props.at} value={picture()} onChange={picture.set} /> }} />
        <If when={failure()}><Text class="text-sm text-destructive-foreground" accessibilityLiveRegion="polite">{`Not saved: ${failure()}`}</Text></If>
      </View>
    </Dialog>
  );
}
