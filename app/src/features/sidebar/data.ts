// What the sidebar reads and asks for. Rust groups, sorts and searches (vanish-client's
// `sidebar`), and its types come from there; this file only names them. Tests and pictures
// bring their own.
import { Live, type ComposerHandoffAsk, type SidebarAction, type SidebarChat, type SidebarDetails, type SidebarDestination, type SidebarDirection, type SidebarDrop, type SidebarGroupVerb, type SidebarHit, type SidebarMark, type SidebarMenu, type SidebarName, type SidebarOptions, type SidebarProject, type SidebarRow, type SidebarSnooze, type SidebarSummary } from "vanish-native";
import { client, findProject } from "../../shell/api";
import { fixtureSidebar } from "./fixture";
import { liveSidebar } from "./live-data";

export type {
  SidebarActivity as Activity,
  SidebarFilter as Filter,
  ComposerHandoffPlace as ThreadPlace,
  SidebarAction as Action,
  SidebarCardPart as CardPart,
  SidebarDetails as Details,
  SidebarDestination as Destination,
  SidebarDraft as DraftRow,
  SidebarDrop as DropTarget,
  SidebarFold as FoldRow,
  SidebarFolder as FolderRow,
  SidebarGroup as GroupRow,
  SidebarGroupVerb as GroupVerb,
  SidebarHit as SearchHit,
  SidebarMenu as MenuState,
  SidebarMore as MoreRow,
  SidebarOptions as Options,
  SidebarProject as ProjectEntry,
  SidebarPullRequest as PullRequestLink,
  SidebarRow as Row,
  SidebarSection as Section,
  SidebarShelf as ShelfRow,
  SidebarStatus as RowStatus,
  SidebarThread as ThreadRow,
  SidebarVerb as Verb,
  SidebarWorkspace as WorkspaceRow,
} from "vanish-native";

export interface SidebarData {
  keys(): readonly string[];
  /** The row of a key from `keys()`. Only what reads a row that changed runs again. */
  row(key: string): SidebarRow;
  jump(number: number): SidebarDestination | null;
  step(previous: boolean): SidebarDestination | null;
  focus(key: string, direction: SidebarDirection): string | null;
  threadRange(from: string, to: string): string[];
  summary(): SidebarSummary;
  projects(): readonly SidebarProject[];
  /** The project of a key from `projects()`. */
  project(key: string): SidebarProject | undefined;
  /** Asks for the picture of a project whose `pictureOpen` is set; `projects` follows. */
  lookForPicture(project: string): void;
  pictureFailed(project: string): void;
  setOptions(options: SidebarOptions): void;
  /** Null when all of them are gone. */
  menu(chats: SidebarChat[]): SidebarMenu | null;
  releaseSession(chat: SidebarChat, after: string): Promise<void>;
  details(chat: SidebarChat): SidebarDetails | null;
  snoozePresets(server: string): SidebarSnooze[];
  /** Rejects with what the server said. The list shows the change before that. */
  run(chats: SidebarChat[], action: SidebarAction, step: number): Promise<void>;
  /** Takes back what a step did to these, exactly as it was before. */
  undo(step: number, chats: SidebarChat[]): Promise<void>;
  /** The chat to show once these left the list; null starts a new one. */
  next(parked: SidebarChat[]): SidebarChat | null;
  /** `lower`: the pointer is in the lower half of the row it is over. */
  dropTarget(dragged: string, over: string, lower: boolean): SidebarDrop | null;
  drop(dragged: string, over: string, lower: boolean, step: number): Promise<void>;
  /** The order of the projects after such a drop, for `manualOrder`. */
  dropProject(dragged: string, over: string, lower: boolean): string[] | null;
  /** The order of the workspaces after such a drop, for `workspaceOrder`. */
  dropWorkspace(dragged: string, over: string, lower: boolean): string[] | null;
  /** `key` is the key of the group's row. */
  canSnoozeGroup(key: string): boolean;
  runGroup(key: string, verb: SidebarGroupVerb, until: number | null, step: number): Promise<void>;
  /** Without an icon the group has none. */
  editGroup(key: string, name: string, icon: SidebarMark | null): Promise<void>;
  /** Why what was typed is no icon, or null. */
  iconProblem(icon: SidebarMark): string | null;
  /** The threads a query finds, with the messages found for it so far. */
  search(query: string): SidebarHit[];
  /** The threads with the latest activity, newest first. */
  recent(count: number): SidebarHit[];
  /** The last chat visited in the project, falling back to recent activity. */
  latest(project: string): SidebarChat | null;
  /** Keys of the projects a query finds, best first; all for an empty one. */
  searchProjects(query: string): string[];
  /** The places of the names a query finds, best first; all for an empty one. */
  rank(query: string, names: SidebarName[]): number[];
  /** Asks the servers for the query in their messages; `search` follows. */
  lookUp(query: string): void;
  /** How the last `lookUp` stands. */
  messages(): "idle" | "searching" | "failed";
  setProjectPinned(project: string, pinned: boolean): Promise<void>;
  /** `project` is a member's id on the thread's server. */
  moveToProject(chat: SidebarChat, project: string): Promise<void>;
  /** The computers a thread could go on on, and why not on some of them. */
  places(chat: SidebarChat, next: (review: ComposerHandoffAsk) => void, run?: string): () => void;
  /** Starts the move. The thread itself tells how it goes. */
  moveAway(chat: SidebarChat, selection: string, stopFirst?: boolean, prompt?: string | null, revision?: string | null): Promise<void>;
  /** Makes a project of the folder in which a thread without one works. */
  becomeProject(chat: SidebarChat): Promise<void>;
}

// The live data is made here: made by a component or an effect, it would stop following with it.
// The invented data reads the client, which is there only after the modules loaded.
let data: SidebarData | null = Live.fixtures() ? null : liveSidebar();

export const sidebarData = () => (data ??= fixtureSidebar());

/** Other data in its place, before anything is drawn: the pictures' samples. */
export const provideSidebarData = (other: SidebarData) => void (data = other);

/** The servers a project is on, by name, once there are several to choose from. */
export function serversOf(project: SidebarProject): string[] {
  const all = client().connections();
  return all.length < 2 ? [] : all.filter((one) => project.members.some((member) => member.server === one.server)).map((one) => one.label);
}

/** The entry a project stands under. A folder has one, which names only the newest of its projects. */
export function entryOf(server: string, id: string | null): SidebarProject | undefined {
  const entries = sidebarData().projects();
  const where = (is: (member: SidebarProject["members"][number]) => boolean) =>
    entries.find((entry) => entry.members.some((member) => member.server === server && is(member)));
  const named = where((member) => member.id === id);
  if (named) return named;
  const path = findProject(server, id)?.path;
  return path ? where((member) => member.path === path) : undefined;
}

/** The key of a thread's row, as Rust makes it. */
export const rowKey = (chat: SidebarChat) => `${chat.server}:${chat.thread}`;
