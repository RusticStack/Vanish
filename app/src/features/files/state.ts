// What the files panel remembers on this device.
import { remembered } from "../../shell/api";

export const EXPLORER = { min: 160, start: 256, max: 560, file: 256 };

interface View {
  explorer: boolean;
  explorerWidth: number;
  /** Rendered instead of its source, in the panel and in the dialog. */
  markdown: boolean;
  markdownInDialog: boolean;
  table: boolean;
  /** The editor files are opened with. Null: the first one found. */
  editor: string | null;
  /** The open folders of the trees looked at last, by server and folder. */
  open: Record<string, readonly string[]>;
}

const TREES = 20;
const FOLDERS = 100;
const view = remembered<View>("vanish.files", "the files panel's view", {
  explorer: true,
  explorerWidth: EXPLORER.start,
  markdown: false,
  markdownInDialog: true,
  table: true,
  editor: null,
  open: {},
});

export const explorerOpen = () => view.now().explorer;
export const setExplorerOpen = (explorer: boolean) => view.change({ explorer });
export const explorerWidth = () => view.now().explorerWidth;
export const setExplorerWidth = (width: number) => view.change({ explorerWidth: Math.round(Math.min(EXPLORER.max, Math.max(EXPLORER.min, width))) });

export const markdownRendered = (dialog: boolean) => (dialog ? view.now().markdownInDialog : view.now().markdown);
export const renderMarkdown = (dialog: boolean, on: boolean) => view.change(dialog ? { markdownInDialog: on } : { markdown: on });
export const tableRendered = () => view.now().table;
export const renderTable = (table: boolean) => view.change({ table });

export const chosenEditor = () => view.now().editor;
export const chooseEditor = (editor: string) => view.change({ editor });

export const openFolders = (tree: string) => view.now().open[tree] ?? [];
export function keepOpenFolders(tree: string, folders: readonly string[]) {
  const open = { ...view.now().open };
  delete open[tree];
  if (folders.length > 0) open[tree] = folders.slice(0, FOLDERS);
  const trees = Object.keys(open);
  if (trees.length > TREES) delete open[trees[0]!];
  view.change({ open });
}
