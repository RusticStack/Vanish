// The sidebar's part of the stand-in: types as in ext/vanish-native/src/sidebar*, and a module
// without threads. The screens under test bring their own data.
import type { Checks, ListChange, Provider, PullRequestStatus } from "./types";

/** A thread by the server it is on and its id there. */
export interface SidebarChat {
  /** The server it is on. */
  server: string;
  /** Its id on that server. */
  thread: string;
}

/** A part of the list. */
export type SidebarSection = "pinned" | "active" | "working" | "snoozed" | "settled";

/** Three lines, one line in a shelf, one or two under a project, or under a thread group. */
export type SidebarLook = "card" | "slim" | "folder" | "folderTwoLines" | "member";

/** What takes the place of the time; `none` shows the time. */
export type SidebarStatus = "none" | "connecting" | "reconnecting" | "offline" | "pending" | "preparing" | "working" | "goal" | "waiting" | "approval" | "input" | "action" | "limited" | "failed" | "woke" | "done";

/** A pull request of a thread. */
export interface SidebarPullRequest {
  /** Its number on GitHub. */
  number: number;
  /** Its address on GitHub. */
  url: string;
  /** Null until GitHub answered. */
  state?: PullRequestStatus | null;
  /** Null when the server does not say. */
  checks?: Checks | null;
}

/** A thread's row. */
export interface SidebarThread {
  /** The server it is on. */
  server: string;
  /** Its id on that server. */
  thread: string;
  /** How much of it the row shows. */
  look: SidebarLook;
  /** The part of the list it is in. */
  section: SidebarSection;
  /** Its name. */
  title: string;
  /** The server is writing a new title. */
  retitling: boolean;
  /** Key of its project; null for a chat without one. */
  project?: string | null;
  /** The project's name. */
  projectTitle?: string | null;
  /** The server's name. */
  serverLabel: string;
  /** The server is this computer. */
  thisMachine: boolean;
  /** The git branch it works on. */
  branch?: string | null;
  /** It works in a folder of its own. */
  inWorktree: boolean;
  /** The agent it runs, then those it was handed off from, newest first. */
  providers: (Provider)[];
  /** What takes the place of the time. */
  status: SidebarStatus;
  /** Epoch milliseconds since when it works or waits. */
  statusSince?: number | null;
  /** Nothing here needs a look. */
  recedes: boolean;
  /** Finished since it was last looked at. */
  unread: boolean;
  /** The last activity, or when it was settled. */
  time?: number | null;
  /** When it wakes. */
  wakesAt?: number | null;
  /** Kept at the top. */
  pinned: boolean;
  /** The pull request the row names. */
  pullRequest?: SidebarPullRequest | null;
  /** How many pull requests it has. */
  pullRequests: number;
  /** How many subagents it runs. */
  subagents: number;
  /** It is the chat on screen. */
  open: boolean;
  /** It can be snoozed now. */
  canSnooze: boolean;
  /** The thread group it is listed under. */
  group?: string | null;
  /** The last of its group. */
  lastInGroup: boolean;
}

/** The icon someone chose. */
export interface SidebarMark {
  /** What `value` is. */
  kind: SidebarMarkKind;
  /** A lucide name, an emoji or letters. */
  value: string;
  /** The name of its color. */
  color?: string | null;
}

/** What an icon is drawn from. */
export type SidebarMarkKind = "lucide" | "emoji" | "monogram";

/** The heading of a thread group. */
export interface SidebarGroup {
  /** The group's id. */
  group: string;
  /** What the options call its fold. */
  collapseKey: string;
  /** The part of the list it is in. */
  section: SidebarSection;
  /** Its name. */
  name: string;
  /** The icon someone chose. */
  icon?: SidebarMark | null;
  /** Its threads in this part of the list. */
  members: (SidebarChat)[];
  /** The settled shelf shows only some of its threads. */
  partial: boolean;
  /** Its threads are folded away. */
  collapsed: boolean;
  /** The open chat is one of its threads. */
  active: boolean;
  /** The most urgent status of its threads, while collapsed. */
  status: SidebarStatus;
  /** How many pull requests its threads have. */
  pullRequests: number;
  /** All its threads wake at this time. */
  wakesAt?: number | null;
}

/** What the threads a folder hides want. */
export type SidebarDot = "attention" | "failed" | "working" | "unread";

/** The heading of a project. */
export interface SidebarFolder {
  /** The project's key. */
  project: string;
  /** Its name. */
  title: string;
  /** Kept at the top. */
  pinned: boolean;
  /** Its threads are folded away. */
  collapsed: boolean;
  /** How many threads it hides. */
  hidden: number;
  /** What the threads it hides want. */
  dot?: SidebarDot | null;
}

/** The parts of the list that fold. */
export type SidebarShelfKind = "working" | "snoozed" | "settled";

/** The heading of the working, snoozed or settled threads. */
export interface SidebarShelf {
  /** Which of them. */
  section: SidebarShelfKind;
  /** How many threads it holds. */
  count: number;
  /** They are listed. */
  open: boolean;
  /** The first shelf of the list: it is pushed to the bottom of a short list. */
  first: boolean;
}

/** Shows more rows. */
export interface SidebarMore {
  /** Null for the settled shelf. */
  project?: string | null;
  /** How many are hidden. */
  count: number;
  /** All are shown: the row folds them again. */
  less: boolean;
}

/** A new chat with text that is not sent. */
export interface SidebarDraft {
  /** Its key among the drafts. */
  draft: string;
  /** The server it would start on. */
  server: string;
  /** The project's id on that server. */
  projectId?: string | null;
  /** The project's key. */
  project?: string | null;
  /** Its first line. */
  preview: string;
  /** It is on screen. */
  open: boolean;
}

/** What a row is. */
export type SidebarRowKind = "thread" | "group" | "folder" | "shelf" | "more" | "draft" | "divider";

/** One line of the list. Exactly the part that `kind` names is there. */
export interface SidebarRow {
  /** Which part is there. */
  kind: SidebarRowKind;
  /** The number of its jump shortcut. */
  jump?: number | null;
  /** A thread. */
  thread?: SidebarThread | null;
  /** The heading of a thread group. */
  group?: SidebarGroup | null;
  /** The heading of a project. */
  folder?: SidebarFolder | null;
  /** The heading of a shelf. */
  shelf?: SidebarShelf | null;
  /** Shows more rows. */
  more?: SidebarMore | null;
  /** An unsent new chat. */
  draft?: SidebarDraft | null;
}

/** Why there is nothing to show. */
export type SidebarEmpty = "loading" | "noProjects" | "noThreads" | "noneInScope" | "noneActiveInScope" | "noneOnServers";

/** The list as a whole. */
export interface SidebarSummary {
  /** Null while there are rows. */
  empty?: SidebarEmpty | null;
  /** When time alone changes the list: call `tick` then. */
  changesAt?: number | null;
}

/** One checkout of a project. */
export interface SidebarMember {
  /** The server it is on. */
  server: string;
  /** The project's id on that server. */
  id: string;
  /** The folder on that server. */
  path: string;
}

/** A project as the sidebar groups it: one repository can be on several servers. */
export interface SidebarProject {
  /** Stays the same while it is the same project. */
  key: string;
  /** The name people see. */
  title: string;
  /** Its checkouts. A new chat starts in the first. */
  members: (SidebarMember)[];
  /** Kept at the top. */
  pinned: boolean;
  /** The icon someone chose. */
  icon?: SidebarMark | null;
}

/** The order of projects. */
export type SidebarProjectOrder = "updated" | "created" | "manual";

/** Which checkouts are one project. */
export type SidebarGrouping = "repository" | "repositoryPath" | "separate";

/** An unsent new chat as the app keeps it. */
export interface SidebarUnsent {
  /** Its key among the drafts. */
  key: string;
  /** The server it would start on. */
  server: string;
  /** The project's id on that server. */
  projectId?: string | null;
  /** Its first line. */
  preview: string;
  /** Epoch milliseconds. */
  createdAt: number;
}

/** The choices the list follows. They are this device's, not the server's. */
export interface SidebarOptions {
  /** The chat on screen. */
  open?: SidebarChat | null;
  /** The unsent new chat on screen. */
  openDraft?: string | null;
  /** Only these projects; empty shows all. */
  scope: (string)[];
  /** Servers whose threads are left out. */
  hiddenServers: (string)[];
  /** The working shelf lists its threads. */
  workingOpen: boolean;
  /** The snoozed shelf lists its threads. */
  snoozedOpen: boolean;
  /** The settled shelf lists its threads. */
  settledOpen: boolean;
  /** How many settled threads an open shelf shows. */
  settledShown: number;
  /** Groups whose fold differs from how their section starts. */
  toggledGroups: (string)[];
  /** Threads under their project's heading instead of cards. */
  byProject: boolean;
  /** Two lines for each thread under a project. */
  twoLines: boolean;
  /** The order of the projects. */
  projectOrder: SidebarProjectOrder;
  /** The order someone made. */
  manualOrder: (string)[];
  /** Projects whose threads are folded away. */
  collapsedProjects: (string)[];
  /** Projects that show all their threads. */
  expandedProjects: (string)[];
  /** Running threads get their own shelf. */
  workingShelf: boolean;
  /** Which checkouts are one project. */
  grouping: SidebarGrouping;
  /** Unsent new chats. */
  drafts: (SidebarUnsent)[];
}

/** One choice of the snooze menu. */
export interface SidebarSnooze {
  /** Its id in the settings. */
  id: string;
  /** Its words. */
  label: string;
  /** When that is, such as "Tue 9:00 AM". */
  when: string;
  /** Epoch milliseconds. */
  until: number;
}

/** A thread group a menu offers. */
export interface SidebarGroupChoice {
  /** The group's id. */
  id: string;
  /** Its name. */
  name: string;
}

/** What a menu over one or several threads has to know. The counts say how many of them each action is for. */
export interface SidebarMenu {
  /** How many threads there are. */
  count: number;
  /** Kept at the top. */
  pinned: number;
  /** Finished and put away. */
  settled: number;
  /** Asleep. */
  snoozed: number;
  /** A run holds these: they can be neither archived nor moved. */
  running: number;
  /** All of them can be snoozed now. */
  canSnooze: boolean;
  /** They can be marked as unread. */
  canMarkUnread: number;
  /** The server is writing a title for these. */
  retitling: number;
  /** They are in a group. */
  grouped: number;
  /** The groups they can join; null while a server has groups off. */
  groups?: (SidebarGroupChoice)[] | null;
  /** The name of a single thread, else empty. */
  title: string;
  /** The branch of a single thread. */
  branch?: string | null;
  /** The folder a single thread works in. */
  path?: string | null;
  /** A single thread can move to another project. */
  canMove: boolean;
  /** The folder of a single chat without a project can become one. */
  canBecomeProject: boolean;
}

/** Why a thread stopped. */
export type SidebarProblem = "limit" | "error";

/** The hover card of a thread. */
export interface SidebarDetails {
  /** Its name. */
  title: string;
  /** Key of its project; null for a chat without one. */
  project?: string | null;
  /** The project's name. */
  projectTitle?: string | null;
  /** The server's name. */
  server: string;
  /** The server is this computer. */
  thisMachine: boolean;
  /** The git branch it works on. */
  branch?: string | null;
  /** The last folder of its worktree's path. */
  worktree?: string | null;
  /** Whose agent it runs. */
  provider?: Provider | null;
  /** The model's name. */
  model?: string | null;
  /** The account's name while there are several. */
  account?: string | null;
  /** The accounts it was handed off from, oldest first. */
  earlier: (string)[];
  /** Why it stopped. */
  problem?: SidebarProblem | null;
  /** Its pull requests in the order they were linked. */
  pullRequests: (SidebarPullRequest)[];
}

/** What to do with threads. */
export type SidebarVerb = "pin" | "unpin" | "settle" | "unsettle" | "snooze" | "wake" | "dismissWoke" | "markUnread" | "rename" | "retitle" | "archive" | "unarchive" | "delete" | "group" | "ungroup";

/** What to do with threads, and what that needs. */
export interface SidebarAction {
  /** What to do. */
  verb: SidebarVerb;
  /** For `snooze`: epoch milliseconds. */
  until?: number | null;
  /** For `rename`. */
  title?: string | null;
  /** For `group`: the id of one the menu offers. */
  group?: string | null;
  /** For `group`: the name of a new one. */
  name?: string | null;
}

/** What a drop does to a thread besides moving it. */
export type SidebarDropVerb = "none" | "pin" | "unpin" | "settle" | "unsettle" | "wake";

/** Where a drop would put the dragged row. */
export interface SidebarDrop {
  /** The part of the list. */
  section: SidebarSection;
  /** The row the line is drawn before; null at the end of the section. */
  before?: string | null;
  /** The group it would be in. */
  group?: string | null;
  /** What happens to it besides. */
  verb: SidebarDropVerb;
}

/** What to do with the threads under a group's heading. */
export type SidebarGroupVerb = "pin" | "settle" | "snooze" | "wake" | "dissolve";

/** A stretch of a message. */
export interface SidebarPart {
  /** Its words. */
  text: string;
  /** The query found this. */
  hit: boolean;
}

/** A thread the search lists. */
export interface SidebarHit {
  /** The server it is on. */
  server: string;
  /** Its id on that server. */
  thread: string;
  /** Its name. */
  title: string;
  /** Key of its project; null for a chat without one. */
  project?: string | null;
  /** The project's name. */
  projectTitle?: string | null;
  /** Finished and put away. */
  settled: boolean;
  /** The last activity. */
  time?: number | null;
  /** The number of the pull request the query found. */
  pullRequest?: number | null;
  /** Where a message has the query, in parts; empty when the title has it. */
  excerpt: (SidebarPart)[];
}

/** The list of projects and threads. */
export interface SidebarModule {
  /** The key of every row, from top to bottom. */
  keys(): (string)[];
  /** One row, or null when it is not in the list. */
  row(key: string): SidebarRow | null;
  /** Hears how the list changes. */
  onChange(listener: (value: ListChange) => void): () => void;
  /** The list as a whole. */
  summary(): SidebarSummary;
  /** Hears every later summary. */
  onSummary(listener: (value: SidebarSummary) => void): () => void;
  /** The projects someone can choose, in the order of the list. */
  projects(): (SidebarProject)[];
  /** Hears every later state of them. */
  onProjects(listener: (value: (SidebarProject)[]) => void): () => void;
  /** Lists by other choices from now on. */
  setOptions(options: SidebarOptions): void;
  /** Lists again because the time a summary named has come. */
  tick(): void;
  /** What a menu over these threads has to know; null when all of them are gone. */
  menu(chats: (SidebarChat)[]): SidebarMenu | null;
  /** The hover card of a thread; null when it is gone. */
  details(server: string, thread: string): SidebarDetails | null;
  /** The snooze menu of a server. `utc_offset` is in minutes. */
  snoozes(server: string, utcOffset: number, hour24: boolean): (SidebarSnooze)[];
  /** Does something with threads. The list shows it at once and takes back what is refused. */
  run(chats: (SidebarChat)[], action: SidebarAction): Promise<void>;
  /** Takes back the last action that can be, exactly as it was before. */
  undo(): Promise<void>;
  /** The chat to show once these left the list; null starts a new one. Ask before the action. */
  next(parked: (SidebarChat)[]): SidebarChat | null;
  /** Where a drop of one row on another would land; null where it would change nothing. */
  dropTarget(dragged: string, over: string, lower: boolean): SidebarDrop | null;
  /** Drops a row there. */
  drop(dragged: string, over: string, lower: boolean): Promise<void>;
  /** The order of the projects after one was dropped on another, for `manualOrder`; null where it cannot go. */
  dropProject(dragged: string, over: string, lower: boolean): (string)[] | null;
  /** Whether every thread under a group's heading can be snoozed now. `key` is the row's. */
  canSnoozeGroup(key: string): boolean;
  /** Does something with the threads under a group's heading. `key` is the row's. */
  runGroup(key: string, verb: SidebarGroupVerb, until?: number | null): Promise<void>;
  /** Gives a group a new name. Its icon stays. */
  renameGroup(key: string, name: string): Promise<void>;
  /** The threads a query finds, best first, with what `search_messages` brought for it. */
  search(query: string): (SidebarHit)[];
  /** Whether the servers have to be asked for a query. */
  searchesMessages(query: string): boolean;
  /** Asks every server for a query in its messages; then `search` knows them. False when a later search took its place. */
  searchMessages(query: string): Promise<boolean>;
  /** Keeps a project at the top on every server that has it, or lets it go. */
  setProjectPinned(key: string, pinned: boolean): Promise<void>;
}

const none = () => () => {};
const done = async () => {};
export const Sidebar: SidebarModule = {
  keys: () => [], row: () => null, onChange: none, summary: () => ({ empty: "loading" }), onSummary: none, projects: () => [], onProjects: none,
  setOptions() {}, tick() {}, menu: () => null, details: () => null, snoozes: () => [], run: done, undo: done, next: () => null,
  dropTarget: () => null, drop: done, dropProject: () => null, canSnoozeGroup: () => false, runGroup: done, renameGroup: done,
  search: () => [], searchesMessages: () => false, searchMessages: async () => true, setProjectPinned: done,
};
