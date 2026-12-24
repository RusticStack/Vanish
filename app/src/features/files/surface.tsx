// A file and the tree beside it, in the right panel and in the dialog.
import { computed, effect, signal, Text, untracked, View } from "nsh";
import { Button, focusKeys, Split, SplitPanel } from "../../ui";
import { chatFolder, findProject, type Surface } from "../../shell/api";
import { FileContent, fileLook } from "./content";
import { useDocument, useFolder, type Document } from "./documents";
import type { TextControl } from "./editor";
import { FileExplorer, type ExplorerControl } from "./explorer";
import { FileHeader } from "./header";
import { Strip } from "./notices";
import { dialogFile, openPage, reveal, revealLabel, saveCopy, type FilePlace, type Workspace } from "./open";
import { fileName, isAbsolute, sizeText, wholePath } from "./paths";
import { EXPLORER, explorerOpen, explorerWidth, setExplorerOpen, setExplorerWidth } from "./state";

export interface FileSurfaceControl {
  find: () => void;
}

/** As much of a file as the server sends at once. */
const READ = 1024 * 1024;

export function FileSurface(props: {
  at: Workspace;
  /** Null: the tree alone. */
  path: string | null;
  place?: Surface["place"];
  dialog?: boolean;
  onOpen: (path: string, how: { preview: boolean; focus: boolean } & FilePlace) => void;
  onFolder: (path: string) => void;
  /** The file was changed. */
  onEdit: () => void;
  control?: (control: FileSurfaceControl) => void;
}) {
  const place = chatFolder(
    () => props.at.chat,
    () => props.at.projectId,
    () => props.at.server,
  );
  const folder = computed(() => place().path ?? null);
  const project = computed(() => findProject(props.at.server, props.at.projectId)?.title ?? (folder() ? fileName(folder()!) : "Files"));
  const outside = computed(() => props.path !== null && isAbsolute(props.path));
  const alone = computed(() => props.path === null);

  const document = useDocument(() => (props.path !== null && folder() ? { server: props.at.server, folder: folder()!, path: props.path } : null));
  const state = () => document()?.state() ?? null;

  // In the dialog the tree starts closed, and that is not remembered.
  const inDialog = signal(false);
  const treeWanted = () => (props.dialog ? inDialog() : explorerOpen());
  const setTree = (on: boolean) => (props.dialog ? inDialog.set(on) : setExplorerOpen(on));
  const isFolder = computed(() => state()?.phase === "folder");
  const withTree = computed(() => folder() !== null && (alone() || (treeWanted() && !outside())));
  const tree = useFolder(() => (withTree() ? { server: props.at.server, path: folder()! } : null));
  effect(() => {
    if (isFolder()) untracked(() => props.onFolder(props.path!));
  });

  const look = fileLook(state, () => props.place, untracked(() => props.dialog ?? false));

  let text: TextControl | null = null;
  let explorer: ExplorerControl | undefined;
  let focusNext = false;
  const find = () => (text ? text.find() : explorer?.search());
  props.control?.({ find });

  const open = (path: string, how: { preview: boolean; focus: boolean } & FilePlace) => {
    if (path === props.path && how.focus) text?.focus();
    else focusNext = how.focus;
    props.onOpen(path, how);
  };
  const whole = () => wholePath(folder() ?? "", props.path ?? "");
  const save = () => void saveCopy(props.at.server, folder() ?? "", props.path!);

  const body = (shown: Document) => (
    <FileContent
      at={props.at}
      document={shown}
      look={look}
      place={props.place}
      folder={folder() ?? ""}
      whole={whole()}
      hint={outside() ? undefined : `Workspace folder: ${folder()}. Check the link's path or locate the file in Files.`}
      takesFocus={() => {
        const now = focusNext;
        focusNext = false;
        return now;
      }}
      onSave={save}
      more={
        <If when={place().local}>
          <Button variant="outline" size="sm" label={revealLabel(place().windows ?? false)} onPress={() => void reveal(props.at.server, whole())} />
        </If>
      }
      onOpen={open}
      onEdit={() => props.onEdit()}
      onEnlarge={props.dialog ? undefined : () => dialogFile.set({ at: props.at, path: shown.path })}
      control={(next) => (text = next)}
    />
  );

  const problem = computed(() => {
    const { path } = place();
    return path === null || path === undefined ? "Files are only available when a project is open." : null;
  });
  const keys = focusKeys(props.dialog ? { "mod+f": find } : {});
  return (
    <If when={problem() === null} else={<Text class="p-4 text-sm text-muted-foreground">{problem() ?? ""}</Text>}>
      <View class="min-h-0 flex-1" {...keys}>
        <If when={!alone()}>
          <FileHeader
            at={props.at}
            place={place()}
            project={project()}
            path={props.path ?? ""}
            document={document()}
            look={look}
            explorer={outside() ? undefined : treeWanted()}
            onExplorer={setTree}
            onOpen={(path) => open(path, { preview: false, focus: true })}
            onFolder={(path) => props.onFolder(path)}
          />
          <Strips document={document()} place={place()} server={props.at.server} path={props.path ?? ""} />
        </If>
        <Split onResize={(sizes) => !untracked(alone) && sizes[1] && setExplorerWidth(sizes[1])}>
          <SplitPanel minSize={EXPLORER.file} visible={!alone()}>
            <Each of={document() ? [document()!] : []} key={(shown) => shown.key}>
              {(shown) => body(untracked(shown))}
            </Each>
          </SplitPanel>
          <SplitPanel
            size={alone() ? null : untracked(explorerWidth)}
            minSize={EXPLORER.min}
            maxSize={alone() ? null : EXPLORER.max}
            fixed={!alone()}
            visible={withTree()}
          >
            <Each of={tree() ? [tree()!] : []} key={(shown) => shown.key}>
              {(shown) => (
                <FileExplorer
                  folder={untracked(shown)}
                  at={props.at}
                  place={place()}
                  name={project()}
                  current={outside() ? null : props.path}
                  onOpen={open}
                  onRefresh={() => untracked(document)?.rust.refresh()}
                  control={(control) => (explorer = control)}
                />
              )}
            </Each>
          </SplitPanel>
        </Split>
      </View>
    </If>
  );
}

/** What the user has to know about the file on screen, above it. */
function Strips(props: { document: Document | null; place: { local: boolean }; server: string; path: string }) {
  const state = () => props.document?.state() ?? null;
  const page = computed(() => state()?.kind === "html" && state()?.phase === "text");
  const preview = () => {
    const { server, folder, path } = props.document!;
    void openPage(server, folder, path);
  };
  return (
    <View>
      <If when={state()?.phase === "text" && state()?.readOnly}>
        <Strip text={state()?.partial ? `The first ${sizeText(READ)} of a file of ${sizeText(state()?.bytes ?? 0)}. It can only be read here.` : "This file can only be read here."}>
          <If when={state()?.offered}>
            <Button variant="outline" size="xs" label="Load all" onPress={() => props.document?.rust.loadAll()} />
          </If>
        </Strip>
      </If>
      <If when={state()?.conflict}>
        <Strip tone="warning" text="The file changed on disk while you were editing. Saving replaces that change.">
          <Button variant="outline" size="xs" label="Save" disabled={state()?.saving} onPress={() => props.document?.rust.overwrite()} />
          <Button variant="outline" size="xs" label="Load the file and drop my changes" disabled={state()?.saving} onPress={() => props.document?.rust.discard()} />
        </Strip>
      </If>
      <If when={state()?.problem}>
        {(problem) => (
          <Strip tone="warning" text={`Could not save file: ${problem()}`}>
            <Button variant="outline" size="xs" label="Try again" disabled={state()?.saving} onPress={() => props.document?.rust.save()} />
          </Strip>
        )}
      </If>
      <If when={page()}>
        <Strip text="This is the page's source.">
          <Button variant="outline" size="xs" icon="globe" label="Open file in preview browser" onPress={preview} />
        </Strip>
      </If>
    </View>
  );
}
