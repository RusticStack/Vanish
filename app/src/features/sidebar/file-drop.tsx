// Files dragged from the computer over the list: on a thread they go into its message, and folders
// become projects.
import { signal, Text, untracked, View } from "nsh";
import { attempt, offerFiles } from "../../shell/api";
import { pathOf } from "../../shell/file-uri";
import { Icon, toast } from "../../ui";
import { startThread } from "./actions";
import { adding } from "./add-data";

/** What the files are over: the key of a row, or `LIST`. */
const over = signal<string | null>(null);
const LIST = "";
/** Folders are among them. */
const folders = signal(false);

export const filesOver = (row: string) => over() === row;

interface Target {
  /** The key of its draft. */
  draft: string;
  open: () => void;
}

const nameOf = (path: string) => path.replace(/[\\/]+$/, "").split(/[\\/]/).pop() ?? path;

async function addFolders(paths: readonly string[]) {
  const server = adding().here();
  if (server == null) return void toast({ type: "error", title: "The server of this computer is not connected", description: "Try again when it is." });
  let last: string | null = null;
  // One after the other, so the last one is the one that stays open.
  for (const path of paths) await attempt(`Could not add "${nameOf(path)}"`, adding().addFolder(server, path).then((id) => (last = id)));
  if (last !== null) startThread(server, last);
}

function dropped(uris: readonly string[], target: Target | null) {
  over.set(null);
  if (uris.length === 0) return;
  const paths = uris.map(pathOf);
  const isFolder = new Set(adding().folders(paths));
  const files = paths.filter((path) => !isFolder.has(path));
  if (files.length > 0 && target) {
    target.open();
    offerFiles(target.draft, files.map((path) => ({ path })));
  } else if (files.length > 0) toast({ type: "info", title: "Only folders can be added as projects", description: "Drop files on a thread to attach them." });
  if (isFolder.size > 0) void addFolders([...isFolder]);
}

const takes = (place: () => string, target: () => Target | null) => ({
  onFileDragEnter: ({ uris }: { uris: string[] }) => {
    folders.set(uris.length > 0 && adding().folders(uris.map(pathOf)).length > 0);
    over.set(untracked(place));
  },
  // The next place may have said already that they are over it.
  onFileDragLeave: () => over.update((now) => (now === untracked(place) ? null : now)),
  onFileDrop: ({ uris }: { uris: string[] }) => dropped(uris, untracked(target)),
});

/** The props of a row whose message takes files. */
export const rowTakesFiles = (row: () => string, target: () => Target) => takes(row, target);
/** The props of the list around the rows. */
export const listTakesFiles = () => takes(() => LIST, () => null);

/** Says over the list what a drop there does. */
export function FileDropHint() {
  return (
    <If when={over() === LIST}>
      <View class="pointer-events-none absolute inset-1.5 items-center justify-center gap-2 rounded-lg border border-primary/70 bg-sidebar/90 px-4">
        <Icon name={folders() ? "folder-plus" : "paperclip"} size="lg" tone="sidebar-muted" />
        <Text class="text-center text-sm text-sidebar-foreground">{folders() ? "Drop folders to add projects" : "Drop files on a thread to attach them"}</Text>
      </View>
    </If>
  );
}
