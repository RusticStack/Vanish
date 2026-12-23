// What the sidebar reads and asks for. Rust groups, sorts and searches (vanish-client's
// `sidebar`); this file only names it. The binding and the invented data both implement it.
import type { ChatRef } from "../../shell/api";
import type { ProviderName } from "../../ui";

export type Section = "pinned" | "active" | "working" | "snoozed" | "settled";

/** Three lines, one line in a shelf, one or two under a project, or under a thread group. */
export type Look = "card" | "slim" | "folder" | "folderTwoLines" | "member";

/** What takes the place of the time; `none` shows the time. */
export type RowStatus =
  | "none"
  | "connecting"
  | "reconnecting"
  | "offline"
  | "pending"
  | "preparing"
  | "working"
  | "goal"
  | "waiting"
  | "approval"
  | "input"
  | "action"
  | "limited"
  | "failed"
  | "woke"
  | "done";

export interface PullRequestLink {
  number: number;
  url: string;
  /** Null until GitHub answered. */
  state: "draft" | "open" | "merged" | "closed" | null;
  checks: "passing" | "failing" | "pending" | null;
}

export interface ThreadRow {
  server: string;
  thread: string;
  look: Look;
  section: Section;
  title: string;
  /** The server is writing a new title. */
  retitling: boolean;
  /** Key of its project among `projects()`; null for a chat without one. */
  project: string | null;
  projectTitle: string | null;
  /** Named only while there is more than one server, or the row's layout asks for it. */
  serverLabel: string | null;
  thisMachine: boolean;
  branch: string | null;
  inWorktree: boolean;
  /** The agent it runs, then those it was handed off from, newest first. */
  providers: ProviderName[];
  status: RowStatus;
  /** Epoch milliseconds since when it works or waits. */
  statusSince: number | null;
  /** Nothing here needs a look: it is drawn quieter. */
  recedes: boolean;
  unread: boolean;
  time: number | null;
  wakesAt: number | null;
  pinned: boolean;
  pullRequest: PullRequestLink | null;
  pullRequests: number;
  subagents: number;
  open: boolean;
  canSnooze: boolean;
  group: string | null;
  lastInGroup: boolean;
}

export interface Mark {
  /** A lucide name, an emoji or letters, as the user chose. */
  kind: "lucide" | "emoji" | "monogram";
  value: string;
  color: string | null;
}

export interface GroupRow {
  group: string;
  collapseKey: string;
  section: Section;
  name: string;
  icon: Mark | null;
  members: ChatRef[];
  partial: boolean;
  collapsed: boolean;
  active: boolean;
  status: RowStatus;
  pullRequests: number;
  wakesAt: number | null;
}

export interface FolderRow {
  project: string;
  title: string;
  pinned: boolean;
  collapsed: boolean;
  hidden: number;
  dot: "attention" | "failed" | "working" | "unread" | null;
}

export interface ShelfRow {
  section: "working" | "snoozed" | "settled";
  count: number;
  open: boolean;
  first: boolean;
}

export interface MoreRow {
  /** Null for the settled shelf. */
  project: string | null;
  count: number;
  less: boolean;
}

export interface DraftRow {
  draft: string;
  server: string;
  projectId: string | null;
  project: string | null;
  projectTitle: string | null;
  preview: string;
  open: boolean;
}

/** One line of the list. Exactly the part that `kind` names is there. */
export interface Row {
  kind: "thread" | "group" | "folder" | "shelf" | "more" | "draft" | "divider";
  /** The number of its jump shortcut. */
  jump?: number | null;
  thread?: ThreadRow | null;
  group?: GroupRow | null;
  folder?: FolderRow | null;
  shelf?: ShelfRow | null;
  more?: MoreRow | null;
  draft?: DraftRow | null;
}

export type Empty = "loading" | "noProjects" | "noThreads" | "noneInScope" | "noneActiveInScope" | "noneOnServers";

export interface Summary {
  empty: Empty | null;
  /** Older settled threads: nothing more, more to ask for, being read, or refused. */
  older: "none" | "more" | "loading" | "failed";
}

export interface ProjectMember {
  server: string;
  id: string;
  path: string;
}

/** A project as the sidebar groups it: one repository can be on several servers. */
export interface ProjectEntry {
  key: string;
  title: string;
  members: ProjectMember[];
  pinned: boolean;
  icon: Mark | null;
  /** The address of its own picture. */
  picture: string | null;
}

/** The choices the list follows. They are this device's, not the server's. */
export interface Options {
  open: ChatRef | null;
  openDraft: string | null;
  scope: string[];
  hiddenServers: string[];
  workingOpen: boolean;
  snoozedOpen: boolean;
  settledOpen: boolean;
  settledShown: number;
  toggledGroups: string[];
  byProject: boolean;
  twoLines: boolean;
  projectOrder: "updated" | "created" | "manual";
  manualOrder: string[];
  collapsedProjects: string[];
  expandedProjects: string[];
  workingShelf: boolean;
  drafts: { key: string; server: string; projectId: string | null; preview: string; createdAt: number }[];
}

export interface SnoozePreset {
  id: string;
  label: string;
  /** When that is, such as "Tue 9:00 AM". */
  when: string;
  until: number;
}

/** What a menu over one or several threads has to know. */
export interface MenuState {
  count: number;
  pinned: number;
  settled: number;
  snoozed: number;
  running: number;
  canSnooze: boolean;
  canMarkUnread: number;
  retitling: number;
  grouped: number;
  groups: { id: string; name: string }[];
  title: string;
  branch: string | null;
  path: string | null;
  canMove: boolean;
  canBecomeProject: boolean;
}

/** The hover card of a thread. */
export interface Details {
  title: string;
  project: string | null;
  projectTitle: string | null;
  server: string;
  thisMachine: boolean;
  branch: string | null;
  worktree: string | null;
  provider: ProviderName | null;
  model: string | null;
  /** The account's name while there are several. */
  account: string | null;
  earlier: string[];
  problem: "limit" | "error" | null;
  pullRequests: PullRequestLink[];
}

export type Action =
  | { do: "pin" | "unpin" | "settle" | "unsettle" | "wake" | "markUnread" | "retitle" | "archive" | "unarchive" | "delete" | "ungroup" | "dismissWoke" }
  | { do: "snooze"; until: number }
  | { do: "rename"; title: string }
  | { do: "group"; id: string | null; name: string };

export interface DropTarget {
  section: Section;
  /** The row the line is drawn before; null at the end of the section. */
  before: string | null;
  group: string | null;
  verb: "none" | "pin" | "unpin" | "settle" | "unsettle" | "wake";
}

export interface SearchHit {
  server: string;
  thread: string;
  title: string;
  project: string | null;
  projectTitle: string | null;
  settled: boolean;
  time: number | null;
  /** The pull request number the query matched. */
  pullRequest: number | null;
  /** Where the message text matched: before, the match, after. */
  excerpt: { before: string; match: string; after: string } | null;
}

export interface SearchResult {
  query: string;
  hits: SearchHit[];
  /** Message texts are still being searched. */
  searching: boolean;
  failed: boolean;
}

export interface SidebarData {
  keys(): readonly string[];
  /** The row of a key from `keys()`. Only what reads a row that changed runs again. */
  row(key: string): Row;
  summary(): Summary;
  projects(): readonly ProjectEntry[];
  setOptions(options: Options): void;
  menu(chats: readonly ChatRef[]): MenuState;
  details(chat: ChatRef): Details | null;
  snoozePresets(server: string): SnoozePreset[];
  /** Rejects with what the server said. The list shows the change before that. */
  run(chats: readonly ChatRef[], action: Action): Promise<void>;
  /** The chat to show once these left the list; null starts a new one. */
  next(parked: readonly ChatRef[]): ChatRef | null;
  dropTarget(dragged: string, over: string, lower: boolean): DropTarget | null;
  drop(dragged: string, target: DropTarget): Promise<void>;
  loadOlder(): void;
  search(query: string): SearchResult;
  setProjectPinned(project: string, pinned: boolean): Promise<void>;
}

let current: SidebarData | null = null;

/** Set once at startup, before the sidebar renders. */
export function provideSidebarData(data: SidebarData) {
  current = data;
}

export function sidebarData(): SidebarData {
  if (!current) throw new Error("no sidebar data provided");
  return current;
}
