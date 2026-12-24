// A file and the tree beside it, in the right panel and in the dialog.
import { computed, effect, signal, Text, untracked, View } from "nsh";
import { Button, focusKeys, Spinner, Split, SplitPanel } from "../../ui";
import { attempt, chatFolder, findProject, setting, type Surface } from "../../shell/api";
import { openInBrowser } from "../../shell/browser";
import { Files } from "vanish-native";
import { ArchiveView } from "./archive";
import { DatabaseView } from "./database";
import { DiagramView } from "./diagram";
import { useDocument, useFolder, type Document } from "./documents";
import { TextEditor, type TextControl } from "./editor";
import { FileExplorer, type ExplorerControl } from "./explorer";
import { FontView } from "./font";
import { FileHeader } from "./header";
import { ImageView } from "./image";
import { MarkdownView } from "./markdown";
import { AudioView, VideoView } from "./media";
import { NotebookView } from "./notebook";
import { LoadingFile, NoPreview, ReadFailure, Strip } from "./notices";
import { saveCopy, reveal, revealLabel, type FilePlace, type Workspace } from "./open";
import { fileName, isAbsolute, sizeText, wholePath } from "./paths";
import { EXPLORER, explorerOpen, explorerWidth, isRendered, setExplorerOpen, setExplorerWidth, setRendered as remember, type Rendered } from "./state";
import { TableView } from "./table";

export interface FileSurfaceControl {
  find: () => void;
}

/** As much of a file as the server sends at once. */
const READ = 1024 * 1024;

const INSIDE = ["archive", "database", "font", "audio", "video"] as const;
type Inside = (typeof INSIDE)[number];
type Shown = "loading" | "failed" | "folder" | "image" | "none" | Rendered | "text" | Inside;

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
  const folder = computed(() => place()?.path ?? null);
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

  // A line that a link names is shown in the source, until the user asks for the other view.
  const dismissed = signal(0);
  const atLine = computed(() => props.place?.line !== undefined && props.place.request !== dismissed());
  const kind = computed(() => state()?.kind ?? "other");
  const drawn = computed<Rendered | null>(() => {
    const now = kind();
    if (now === "notebook") return state()?.notebook ? now : null;
    return now === "markdown" || now === "table" || now === "diagram" ? now : null;
  });
  const rendered = computed(() => !atLine() && drawn() !== null && isRendered(drawn()!, props.dialog ?? false));
  const setRendered = (on: boolean) => {
    dismissed.set(props.place?.request ?? 0);
    const now = untracked(drawn);
    if (now) remember(now, props.dialog ?? false, on);
  };
  const wrap = signal(setting("wordWrap"));

  const view = computed<Shown>(() => {
    const phase = state()?.phase ?? "loading";
    if (phase === "none") return INSIDE.find((one) => one === kind()) ?? "none";
    if (phase !== "text") return phase;
    return rendered() ? drawn()! : "text";
  });

  let text: TextControl | undefined;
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

  const nothing = (text: string) => (
    <NoPreview title="No preview for this file" text={text}>
      <Button variant="outline" size="sm" label="Save a copy…" onPress={save} />
      <If when={place()?.local}>
        <Button variant="outline" size="sm" label={revealLabel(place()?.windows ?? false)} onPress={() => void reveal(props.at.server, whole())} />
      </If>
    </NoPreview>
  );

  const body = (shown: Document) => {
    text = undefined;
    const control = (next: TextControl) => (text = next);
    const { rust } = shown;
    switch (view()) {
      case "loading":
      case "folder":
        return <LoadingFile />;
      case "failed":
        return (
          <ReadFailure
            message={state()?.message ?? "The file could not be accessed or read. It may be missing or inaccessible."}
            path={whole()}
            hint={outside() ? undefined : `Workspace folder: ${folder()}. Check the link's path or locate the file in Files.`}
            onRetry={() => rust.refresh()}
          />
        );
      case "image":
        return <If when={state()?.url}>{(url) => <ImageView url={url()} name={fileName(props.path ?? "")} />}</If>;
      case "none":
        return nothing(noPreview(props.path ?? ""));
      case "archive":
        return <ArchiveView document={shown} />;
      case "database":
        return <DatabaseView document={shown} />;
      case "font":
        return <FontView document={shown} damaged={nothing("The font is damaged or unsupported. Save it to open in another app.")} />;
      case "audio":
        return <AudioView document={shown} />;
      case "video":
        return <VideoView document={shown} />;
      case "markdown":
        return (
          <MarkdownView
            document={shown}
            server={props.at.server}
            folder={folder() ?? ""}
            onOpen={(path, at) => open(path, { preview: false, focus: false, ...at })}
            control={control}
          />
        );
      case "table":
        return <TableView document={shown} />;
      case "notebook":
        return <NotebookView document={shown} />;
      case "diagram":
        return <DiagramView document={shown} onSource={() => setRendered(false)} />;
      case "text": {
        const focus = focusNext;
        focusNext = false;
        return <TextEditor document={shown} at={props.at} place={props.place} wrap={wrap()} focus={focus} onEdit={() => props.onEdit()} control={control} />;
      }
    }
  };

  const problem = computed(() => {
    const now = place();
    if (!now) return null;
    return now.path === null || now.path === undefined ? "Files are only available when a project is open." : null;
  });
  const keys = focusKeys(props.dialog ? { "mod+f": find } : {});
  return (
    <If when={problem() === null} else={<Text class="p-4 text-sm text-muted-foreground">{problem() ?? ""}</Text>}>
      <If
        when={place()}
        else={
          <View class="flex-1 flex-row items-center justify-center gap-2">
            <Spinner size="sm" tone="muted" />
            <Text class="text-sm text-muted-foreground">Checking file access…</Text>
          </View>
        }
      >
        {(now) => (
          <View class="min-h-0 flex-1" {...keys}>
            <If when={!alone()}>
              <FileHeader
                at={props.at}
                place={now()}
                project={project()}
                path={props.path ?? ""}
                document={document()}
                wrap={wrap()}
                onWrap={wrap.set}
                source={view() === "text"}
                drawn={drawn()}
                rendered={rendered()}
                onRendered={setRendered}
                explorer={outside() ? undefined : treeWanted()}
                onExplorer={setTree}
                onOpen={(path) => open(path, { preview: false, focus: true })}
                onFolder={(path) => props.onFolder(path)}
              />
              <Strips document={document()} place={now()} server={props.at.server} path={props.path ?? ""} />
            </If>
            <Split onResize={(sizes) => !untracked(alone) && sizes[1] && setExplorerWidth(sizes[1])}>
              <SplitPanel minSize={EXPLORER.file} visible={!alone()}>
                <Each of={document() ? [document()!] : []} key={(shown) => shown.key}>
                  {(shown) => <View class="min-h-0 min-w-0 flex-1">{body(untracked(shown))}</View>}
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
                      place={now()}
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
        )}
      </If>
    </If>
  );
}

/** What the user has to know about the file on screen, above it. */
function Strips(props: { document: Document | null; place: { local: boolean }; server: string; path: string }) {
  const state = () => props.document?.state() ?? null;
  const page = computed(() => state()?.kind === "html" && state()?.phase === "text");
  const preview = async () => {
<<<<<<< HEAD
    const [server, folder, path] = JSON.parse(props.document!.key) as [string, string, string];
    const show = async () => void openInBrowser(await Files.url(server, folder, path));
=======
    const { server, folder, path } = props.document!;
    const show = async () => openSurface("preview", { resource: await Files.url(server, folder, path), title: fileName(path) });
>>>>>>> vanish
    await attempt("Unable to open file in browser", show());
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
          <Button variant="outline" size="xs" icon="globe" label="Open file in preview browser" onPress={() => void preview()} />
        </Strip>
      </If>
    </View>
  );
}

function noPreview(path: string) {
  const ending = /\.([a-z0-9]{1,8})$/i.exec(path)?.[1];
  return ending ? `Save it to open in an app that supports ${ending} files.` : "Save it to open in an app that supports this format.";
}
