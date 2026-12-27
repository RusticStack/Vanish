// What shows a file: its text, a view drawn from it, or what is inside it.
import { Clipboard, computed, signal, untracked, View, type Accessor, type JSX } from "nsh";
import { Files, type FileState } from "vanish-native";
import { Button, toast, type MenuEntry } from "../../ui";
import { attempt, setting, type Surface } from "../../shell/api";
import { ArchiveView } from "./archive";
import { DatabaseView } from "./database";
import { DiagramView } from "./diagram";
import type { Document } from "./documents";
import { TextEditor, type TextControl } from "./editor";
import { FontView } from "./font";
import { ImageView } from "./image";
import { MarkdownView } from "./markdown";
import { AudioView, VideoView } from "./media";
import { NotebookView } from "./notebook";
import { LoadingFile, NoPreview, ReadFailure } from "./notices";
import { copyFile, copyText, type FilePlace, type Workspace } from "./open";
import { fileName, isAbsolute } from "./paths";
import { isRendered, setRendered as remember, type Rendered } from "./state";
import { TableView } from "./table";

const INSIDE = ["archive", "database", "font", "audio", "video"] as const;
type Inside = (typeof INSIDE)[number];
type Shown = "loading" | "failed" | "folder" | "image" | "none" | Rendered | "text" | Inside;

export interface FileLook {
  view: Accessor<Shown>;
  /** The view a text has beside its source. */
  drawn: Accessor<Rendered | null>;
  rendered: Accessor<boolean>;
  setRendered: (on: boolean) => void;
  wrap: Accessor<boolean>;
  setWrap: (on: boolean) => void;
}

/** Which view of a file is on screen. */
export function fileLook(state: Accessor<FileState | null>, place: Accessor<Surface["place"]> = () => undefined, dialog = false): FileLook {
  // A line that a link names is shown in the source, until the user asks for the other view.
  const dismissed = signal(0);
  const atLine = computed(() => place()?.line !== undefined && place()!.request !== dismissed());
  const kind = computed(() => state()?.kind ?? "other");
  const drawn = computed<Rendered | null>(() => {
    const now = kind();
    if (now === "notebook") return state()?.notebook ? now : null;
    return now === "markdown" || now === "table" || now === "diagram" ? now : null;
  });
  const rendered = computed(() => !atLine() && drawn() !== null && isRendered(drawn()!, dialog));
  const wrap = signal(setting("wordWrap"));
  const view = computed<Shown>(() => {
    const phase = state()?.phase ?? "loading";
    if (phase === "none") return INSIDE.find((one) => one === kind()) ?? "none";
    if (phase !== "text") return phase;
    return rendered() ? drawn()! : "text";
  });
  return {
    view,
    drawn,
    rendered,
    setRendered(on) {
      dismissed.set(untracked(place)?.request ?? 0);
      const now = untracked(drawn);
      if (now) remember(now, dialog, on);
    },
    wrap,
    setWrap: wrap.set,
  };
}

export function FileContent(props: {
  at: Workspace;
  document: Document;
  look: FileLook;
  place?: Surface["place"];
  /** The folder its links start in. Left out for a file that came with a message: nothing lies beside it, and the agent knows no path for comments on its lines. */
  folder?: string;
  /** Its whole path, for the message that it cannot be read. */
  whole: string;
  /** It lies on this computer. */
  local?: boolean;
  hint?: string;
  /** Whether its text takes the keyboard as it appears. */
  takesFocus?: () => boolean;
  onSave: () => void;
  /** Beside "Save a copy…" where there is nothing to show. */
  more?: JSX.Element;
  onOpen: (path: string, how: { preview: boolean; focus: boolean } & FilePlace) => void;
  onEdit?: () => void;
  /** Shows an image over the whole app. */
  onEnlarge?: () => void;
  /** Null as soon as a view comes that has no text to search. */
  control: (control: TextControl | null) => void;
}) {
  const shown = untracked(() => props.document);
  const { rust, state, path } = shown;
  const nothing = (text: string) => (
    <NoPreview title="No preview for this file" text={text}>
      <Button variant="outline" size="sm" label="Save a copy…" onPress={() => props.onSave()} />
      {props.more}
    </NoPreview>
  );
  const pictureMenu = (): MenuEntry[] => [
    props.folder !== undefined && { label: "Copy full path", icon: "copy", onSelect: () => void copyText(props.whole, "full path") },
    props.folder !== undefined && !isAbsolute(path) && { label: "Copy relative path", icon: "copy", onSelect: () => void copyText(path, "relative path") },
    { label: "Save image", icon: "download", onSelect: () => props.onSave() },
    { label: "Copy image", icon: "image", onSelect: () => void attempt("Could not copy image", copyPicture(shown)) },
    props.local && { label: "Copy file", icon: "copy", onSelect: () => void copyFile(props.whole) },
  ];
  const body = () => {
    const view = props.look.view();
    untracked(() => props.control(null));
    switch (view) {
      case "loading":
      case "folder":
        return <LoadingFile />;
      case "failed":
        return (
          <ReadFailure
            message={state().message ?? ""}
            path={props.whole}
            hint={props.hint}
            onRetry={() => rust.refresh()}
          />
        );
      case "image":
        return <If when={state().url}>{(url) => <ImageView url={url()} name={fileName(path)} menu={pictureMenu()} onEnlarge={props.onEnlarge} />}</If>;
      case "none":
        return nothing(noPreview(path));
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
            folder={props.folder ?? ""}
            onOpen={(target, at) => props.onOpen(target, { preview: false, focus: false, ...at })}
            control={(control) => props.control(control)}
          />
        );
      case "table":
        return <TableView document={shown} />;
      case "notebook":
        return <NotebookView document={shown} />;
      case "diagram":
        return <DiagramView document={shown} onSource={() => props.look.setRendered(false)} />;
      case "text":
        return (
          <TextEditor
            document={shown}
            at={props.at}
            place={props.place}
            wrap={props.look.wrap()}
            focus={untracked(() => props.takesFocus?.() ?? false)}
            comments={props.folder !== undefined}
            onEdit={() => props.onEdit?.()}
            control={(control) => props.control(control)}
          />
        );
    }
  };
  return <View class="min-h-0 min-w-0 flex-1">{body()}</View>;
}

async function copyPicture({ server, folder, path, state }: Document) {
  const url = untracked(state).url ?? "";
  await Clipboard.writeImage(url.startsWith("data:") ? url : await Files.picture(server, folder, path));
  toast({ type: "success", title: "Image copied" });
}

function noPreview(path: string) {
  const ending = /\.([a-z0-9]{1,8})$/i.exec(path)?.[1];
  return ending ? `Save it to open in an app that supports ${ending} files.` : "Save it to open in an app that supports this format.";
}
