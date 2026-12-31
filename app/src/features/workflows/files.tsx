// The files that define a server's workflows: a list of them, and one in an editor.
import { cleanup, computed, effect, signal, Text, untracked, View } from "nsh";
import { Button as Press, Editor, type EditorDiagnostic, type EditorRef } from "nsh/base";
import { codeFont, setting } from "../../shell/api";
import { Button, cx, Dialog, EmptyState, FindBar, emptyQuery, focusKeys, focusRing, Icon, Input, ScrollArea, trackEditable, type FindQuery } from "../../ui";
import type { RunList, WorkflowFile, WorkflowProblem } from "./data";
import type { Draft } from "./draft";
import { editFile, forgetFile, heldNames, saveFile } from "./edits";
import { folder, type Folder } from "./folder";
import { openFile, place, serverLabel } from "./state";

/** Problems with their lines, in the server's words. */
function Problems(props: { title: string; problems: readonly WorkflowProblem[]; onLine?: (line: number) => void }) {
  return (
    <View class="shrink-0 gap-1 border-b border-border bg-destructive/4 px-4 py-2" role="alert" accessibilityLabel={props.title}>
      <Text class="text-xs font-medium text-destructive-foreground">{props.title}</Text>
      <ScrollArea class="max-h-32">
        <Each of={props.problems} key={(problem) => `${problem.line}:${problem.message}`}>
          {(problem) => (
            <View class="flex-row items-start gap-1.5 py-0.5">
              <If when={problem().line}>
                {(line) => (
                  <Press class={cx("rounded-sm hover:underline", focusRing)} accessibilityLabel={`Go to line ${line()}`} onPress={() => props.onLine?.(line())}>
                    <Text class="font-mono text-xs text-foreground">Line {line()}:</Text>
                  </Press>
                )}
              </If>
              <Text class="min-w-0 flex-1 text-xs text-muted-foreground">
                {problem().line ? problem().message.replace(/^line \d+, /, "") : problem().message}
              </Text>
            </View>
          )}
        </Each>
      </ScrollArea>
    </View>
  );
}

/** What is wrong with the folder as a whole. */
function Between(props: { folder: Folder; list: RunList; file: string | null; draft?: Draft }) {
  const refused = () => {
    const last = props.folder.refusal();
    return last?.at === props.file ? last : null;
  };
  const together = () => props.folder.files()?.problems ?? [];
  return (
    <>
      <If when={props.list.facts().away}>
        <View class="shrink-0 border-b border-border px-4 py-2" role="status">
          <Text class="text-xs text-muted-foreground">
            {props.draft?.queued()
              ? "Waiting for connection. If you edit again, choose Save again to send the new text."
              : `${serverLabel(props.folder.server)} is offline. Edits stay on this device. Choose Save to send them when it reconnects.`}
          </Text>
        </View>
      </If>
      <If when={props.list.facts().away ? null : props.folder.error()}>{(error) => <Problems title="Could not read the workflow files" problems={[{ message: error() }]} />}</If>
      <If
        when={refused()}
        else={
          <If when={together().length > 0}>
            <Problems title="These files do not fit together. What ran before keeps running." problems={together()} />
          </If>
        }
      >
        {(last) => <Problems title={last().deleted ? "Deleted, but what runs has not caught up yet." : "Not deleted. Nothing changed on the server."} problems={last().problems} />}
      </If>
    </>
  );
}

/** Until the files are read: why there are none yet. */
function Unread(props: { folder: Folder; list: RunList }) {
  return (
    <If
      when={props.list.facts().away}
      else={
        <If when={props.folder.error()} else={<Text class="p-6 text-sm text-muted-foreground">Loading the workflow files…</Text>}>
          {(error) => (
            <EmptyState icon="file-code" title="Could not read the workflow files" description={error()} actions={<Button size="sm" variant="outline" label="Try again" onPress={() => void props.folder.read()} />} />
          )}
        </If>
      }
    >
      <EmptyState icon="workflow" title={`${serverLabel(props.folder.server)} is not connected`} description="Its workflows show again when it reconnects. Pick another environment to see its runs." />
    </If>
  );
}

function NewFile(props: { onCreate: (name: string) => void }) {
  const naming = signal<string | null>(null);
  const create = () => {
    const name = naming()?.trim();
    if (!name) return;
    naming.set(null);
    props.onCreate(/\.ya?ml$/i.test(name) ? name : `${name}.yaml`);
  };
  const keys = focusKeys({ escape: () => naming.set(null) });
  return (
    <If when={naming() !== null} else={<Button size="sm" variant="outline" icon="plus" label="New file" onPress={() => naming.set("")} />}>
      <View class="shrink-0 flex-row items-center gap-1" {...keys}>
        <Input size="sm" class="w-48" autoFocus accessibilityLabel="File name" placeholder="release.yaml" value={naming() ?? ""} onChange={naming.set} onSubmit={create} />
        <Button size="sm" variant="outline" label="Create" disabled={!naming()?.trim()} onPress={create} />
      </View>
    </If>
  );
}

export function Files(props: { server: string; list: RunList; grouped?: boolean }) {
  const server = untracked(() => props.server);
  const here = folder(server, untracked(() => props.list));
  const open = (name: string) => openFile(server, name, untracked(() => Boolean(props.grouped)));
  // A new file is nowhere but here until it is saved.
  const listed = (): WorkflowFile[] => {
    const files = here.files()?.files ?? [];
    const fresh = heldNames(server).filter((name) => !files.some((file) => file.name === name));
    return [...files, ...fresh.map((name) => ({ name, source: "", workflows: [], problems: [] }))];
  };
  const about = (file: WorkflowFile) => {
    if (heldNames(server).includes(file.name)) return "Unsaved changes";
    return file.workflows.length === 0 ? "Defines no workflows" : file.workflows.map((workflow) => workflow.replace(/@\d+$/, "")).join(", ");
  };
  return (
    <If when={here.files() !== null || heldNames(server).length > 0} else={<Unread folder={here} list={props.list} />}>
      <View class={props.grouped ? "" : "min-h-0 flex-1"}>
        <Between folder={here} list={props.list} file={null} />
        <View class={props.grouped ? "gap-3" : "w-full max-w-3xl gap-3 self-center p-6"}>
          <View class="flex-row items-center gap-3">
            <Text class="min-w-0 flex-1 text-xs text-muted-foreground">
              <If when={here.files()} else="Drafts on this device">
                {(read) => (
                  <If when={!props.grouped} else={<Text class="font-mono">{read().directory}</Text>}>
                    Every file in <Text class="font-mono text-foreground">{read().directory}</Text> defines workflows. A change to one is picked up without a restart.
                  </If>
                )}
              </If>
            </Text>
            <NewFile onCreate={open} />
          </View>
          <If
            when={listed().length > 0}
            else={
              <View class="rounded-lg border border-dashed border-border p-6">
                <Text class="text-center text-sm text-muted-foreground">No workflows yet. Make the first file here, or ask an agent to write one in that folder.</Text>
              </View>
            }
          >
            <View class="overflow-hidden rounded-lg border border-border" role="list" accessibilityLabel="Workflow files">
              <Each of={listed()} key={(file) => file.name}>
                {(file, index) => (
                  <Press
                    class={cx("flex-row items-center gap-3 border-border px-3 py-2.5 hover:bg-accent/50", index() > 0 && "border-t", focusRing)}
                    accessibilityLabel={file().problems.length > 0 ? `${file().name}, does not load` : file().name}
                    onPress={() => open(file().name)}
                  >
                    <Icon name="file-code" />
                    <View class="min-w-0 flex-1">
                      <Text class="truncate font-mono text-sm text-foreground">{file().name}</Text>
                      <Text class="truncate text-xs text-muted-foreground">{about(file())}</Text>
                    </View>
                    <If when={file().problems.length > 0}>
                      <Text class="shrink-0 text-xs font-medium text-destructive-foreground">Does not load</Text>
                    </If>
                  </Press>
                )}
              </Each>
            </View>
          </If>
        </View>
      </View>
    </If>
  );
}

/** What the bar above the page needs of the open file. */
export interface OpenFile {
  draft: Draft;
  server: string;
  /** Its whole path on the server. */
  path: () => string;
  away: () => boolean;
  /** The file is on the server. */
  saved: () => boolean;
  save: () => void;
  discard: () => void;
  remove: () => void;
}
export const openedFile = signal<OpenFile | null>(null);

const diagnostics = (problems: readonly WorkflowProblem[]): EditorDiagnostic[] =>
  problems.flatMap(({ line, message }) => (line == null ? [] : [{ range: { start: { line: line - 1, column: 0 }, end: { line: line - 1, column: 10_000 } }, severity: "error" as const, message, source: "workflows" }]));

const pathIn = (folder: string, name: string) => folder + (folder.includes("\\") ? "\\" : "/") + name;

function Editing(props: { folder: Folder; list: RunList; name: string }) {
  const { folder: here, name } = untracked(() => ({ folder: props.folder, name: props.name }));
  const onDisk = computed(() => here.files()?.files.find((file) => file.name === name) ?? null);
  const draft = editFile(here.server, name, untracked(onDisk)?.source ?? null);
  let editor: EditorRef | undefined;

  effect(() => {
    if (!here.files()) return;
    const file = onDisk();
    untracked(() => {
      draft.disk(file?.source ?? null);
      if (file?.problems.length === 0) draft.loaded();
    });
  });
  let shown = untracked(draft.adopted);
  effect(() => {
    const adopted = draft.adopted();
    if (adopted === shown) return;
    shown = adopted;
    untracked(() => editor?.setValue(draft.text()));
  });

  const away = () => props.list.facts().away;
  const reviewing = signal<{ source: string | null } | null>(null);
  const write = async () => {
    await saveFile(here.server, name, draft);
    await here.read();
  };
  const save = () => {
    if (untracked(away)) return draft.queue();
    const change = untracked(draft.conflict);
    if (change) reviewing.set(change);
    else void write();
  };
  const replace = () => {
    if (untracked(away) || untracked(reviewing) !== untracked(draft.conflict)) return;
    reviewing.set(null);
    void write();
  };
  const leave = () => place.update((at) => (at.name === "file" && at.file === name ? { name: "files", everywhere: at.everywhere } : at));
  const remove = async () => {
    if (!(await here.remove(name))) return;
    forgetFile(here.server, name);
    leave();
  };
  const discard = () => {
    draft.adopt();
    if (!untracked(onDisk)) leave();
  };
  openedFile.set({
    draft,
    server: here.server,
    path: () => here.files() ? pathIn(here.files()!.directory, name) : name,
    away,
    saved: () => onDisk() !== null,
    save,
    discard,
    remove: () => void remove(),
  });
  cleanup(() => openedFile.set(null));

  const broken = () => (draft.problems().length === 0 ? (onDisk()?.problems ?? []) : []);
  const goTo = (line: number) => {
    editor?.goToLine(line - 1);
    editor?.focus();
  };

  const editable = trackEditable();
  const query = signal<FindQuery | null>(null);
  const found = signal<{ count: number; current: number | null; error: string | null }>({ count: 0, current: null, error: null });
  let field: { focus: () => void } | undefined;
  const find = async () => {
    const selected = (await editor?.selectedText()) ?? "";
    if (untracked(query)) field?.focus();
    else query.set({ ...emptyQuery, text: selected.includes("\n") ? "" : selected });
  };
  const closeFind = () => {
    query.set(null);
    editor?.focus();
  };
  const result = () => {
    if (!query()?.text) return "";
    if (found().error) return "Invalid expression";
    if (found().count === 0) return "No results";
    return found().current === null ? `${found().count} results` : `${found().current! + 1} of ${found().count}`;
  };
  const keys = focusKeys({
    "mod+s": save,
    "mod+f": () => void find(),
    escape: () => (untracked(query) ? closeFind() : editor?.run("singleSelection")),
  });

  return (
    <View class="min-h-0 flex-1" {...keys}>
      <Between folder={here} list={props.list} file={name} draft={draft} />
      <If when={draft.stale()}>
        <View class="shrink-0 flex-row items-center gap-3 border-b border-border px-4 py-2" role="status">
          <Text class="min-w-0 flex-1 text-xs text-muted-foreground">{onDisk() ? "The file changed on disk." : "The file was deleted on disk."} Your edits are still here.</Text>
          <Button size="xs" variant="outline" label="Review" disabled={draft.saving()} onPress={() => reviewing.set(draft.conflict())} />
        </View>
      </If>
      <If when={reviewing()}>
        {(version) => (
          <Dialog
            open
            size="xl"
            title={`${name} on disk`}
            description={version() !== draft.conflict() ? "The file changed again. Close this window and review the latest version." :
              version().source === null ? "The file was deleted. Recreate it with your edits?" : "Replacing this version saves your edits over it. You can copy text from here first."}
            onOpenChange={() => reviewing.set(null)}
            footer={
              <>
                <Button variant="outline" label="Keep editing" onPress={() => reviewing.set(null)} />
                <Button variant="destructive-outline" label={version().source === null ? "Recreate" : "Replace on disk"} disabled={away() || !draft.dirty() || version() !== draft.conflict()} onPress={replace} />
              </>
            }
          >
            <If when={version().source !== null}>
              <Editor class="h-72" accessibilityLabel="Version on disk" defaultValue={version().source ?? ""} language="yaml" softWrap readOnly />
            </If>
          </Dialog>
        )}
      </If>
      <If when={broken().length > 0}>
        <Problems title="The file on disk does not load. The last version that did keeps running." problems={broken()} onLine={goTo} />
      </If>
      <If when={draft.problems().length > 0 && !draft.stale()}>
        <Problems title={draft.written() ? "Saved, but it does not run yet." : "Not saved. Nothing changed on the server."} problems={draft.problems()} onLine={goTo} />
      </If>
      <If when={draft.failure()}>{(why) => <Problems title="Could not save" problems={[{ message: why() }]} />}</If>
      <View class="min-h-0 flex-1">
        <Editor
          ref={(ref: EditorRef) => {
            editor = ref;
            requestAnimationFrame(() => ref.focus());
          }}
          class="min-h-0 flex-1"
          testID="workflow-file"
          accessibilityLabel={`Contents of ${name}`}
          defaultValue={untracked(draft.text)}
          language="yaml"
          softWrap={setting("wordWrap")}
          fontSize={codeFont().fontSize}
          fontFamily={codeFont().fontFamily ?? null}
          lineHeight={Math.round(codeFont().fontSize * 1.55)}
          activeLine
          scrollBeyondLastLine={4}
          diagnostics={diagnostics(draft.problems().length > 0 ? draft.problems() : broken())}
          search={query() ? { query: query()!.text, caseSensitive: query()!.matchCase, wholeWord: query()!.word, regex: query()!.regex } : null}
          classes={{ gutter: "pl-2 pr-3", lineNumber: "text-muted-foreground/70", activeLineNumber: "text-foreground", activeLine: "bg-foreground/4", selection: "bg-primary/30" }}
          onChange={(event) => draft.type(event.value)}
          onSearchChange={(event) => found.set({ count: event.result.count, current: event.result.current ?? null, error: event.result.error ?? null })}
          onFocus={editable.onFocus}
          onBlur={editable.onBlur}
        />
        <If when={query()}>
          {(now) => (
            <FindBar
              ref={(input) => (field = input)}
              query={now()}
              result={result()}
              invalid={now().text !== "" && (found().error !== null || found().count === 0)}
              onChange={query.set}
              onNext={() => editor?.run("findNext")}
              onPrevious={() => editor?.run("findPrevious")}
              onClose={closeFind}
            />
          )}
        </If>
      </View>
    </View>
  );
}

export function File(props: { server: string; list: RunList; name: string }) {
  const here = folder(untracked(() => props.server), untracked(() => props.list));
  // Undo can remove the last local draft while the server is still offline.
  let opened = false;
  const ready = () => (opened ||= here.files() !== null || heldNames(props.server).includes(props.name));
  return (
    <If when={ready()} else={<Unread folder={here} list={props.list} />}>
      <Editing folder={here} list={props.list} name={props.name} />
    </If>
  );
}
