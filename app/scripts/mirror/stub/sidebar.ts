// The sidebar's part of the stand-in: types as in ext/vanish-native/src/{sidebar*,thread_panel,new_project,pull_request}.rs,
// and modules without threads. The screens under test bring their own data.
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
  /** The address of the picture it brings along, unless it has an icon. */
  picture?: string | null;
  /** Whether it brings one along is not known yet: `lookForPicture` finds out. */
  pictureOpen: boolean;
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

/** What holds for one checkout in place of the choice for all. */
export interface SidebarGroupingRule {
  /** The checkout, as `ProjectDetails.group` names it. */
  checkout: string;
  /** Which others it is one project with. */
  grouping: SidebarGrouping;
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
  /** The checkouts it does not hold for. */
  groupingRules: (SidebarGroupingRule)[];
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
  /** The worktree of a single thread; null for one in the project's own folder. */
  worktree?: string | null;
  /** A single thread settles by itself as the settings say, and is not excepted. */
  autoSettles: boolean;
  /** A single thread can move to another project. */
  canMove: boolean;
  /** A single thread can go on on another computer. */
  canMoveAway: boolean;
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
export type SidebarVerb = "pin" | "unpin" | "settle" | "unsettle" | "snooze" | "wake" | "dismissWoke" | "markUnread" | "rename" | "retitle" | "archive" | "unarchive" | "delete" | "group" | "ungroup" | "autoSettle" | "neverSettle";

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
  /** What find in that chat starts with, when a message has the query. */
  find?: string | null;
  /** The message find starts at. */
  message?: string | null;
}

/** Something else the command palette offers. */
export interface SidebarName {
  /** What it is called. */
  name: string;
  /** Other words that lead to it. */
  words: (string)[];
}

/** The picture of a script. */
export type PanelScriptIcon = "play" | "test" | "lint" | "configure" | "build" | "debug";

/** A script of the chat's project. */
export interface PanelScript {
  /** Its id. */
  id: string;
  /** The name people see. */
  name: string;
  /** What runs in the terminal. */
  command: string;
  /** Its picture. */
  icon: PanelScriptIcon;
  /** Runs by itself after a worktree was made. */
  onWorktree: boolean;
  /** Its shell ends when the chat settles. */
  stopOnSettle: boolean;
  /** What the browser opens once it runs. */
  preview?: string | null;
}

/** How fast a limit is used, measured by the time that has passed. */
export type LimitPace = "ahead" | "on" | "under";

/** How close to its end a limit is. */
export type LimitTone = "warning" | "error";

/** One limit of an account. */
export interface PanelLimit {
  /** Its id with the provider. */
  id: string;
  /** Such as "5h" or "Weekly". */
  label: string;
  /** Percent that is left. */
  left: number;
  /** Percent of the time left until it starts over. */
  timeLeft?: number | null;
  /** Null when its time is not known. */
  pace?: LimitPace | null;
  /** Null while there is no need to look. */
  tone?: LimitTone | null;
  /** When it starts over, in epoch milliseconds. */
  resetsAt?: number | null;
}

/** The limits of the account the chat runs on. */
export interface PanelLimits {
  /** Whose agent it is. */
  provider?: Provider | null;
  /** The account's name. */
  label: string;
  /** All of them, in order. */
  limits: (PanelLimit)[];
  /** Which of them the folded line shows. */
  summary: (number)[];
  /** How many it leaves out. */
  more: number;
  /** The line shows the weekly limit, which says enough to stay folded. */
  weekly: boolean;
  /** Why there are none. */
  notice?: string | null;
}

/** How full the model's context is, in tokens. */
export interface PanelContext {
  /** What the conversation takes. */
  used: number;
  /** What the model can hold. */
  max?: number | null;
  /** The used share. */
  percent?: number | null;
  /** Where the provider summarizes by itself. */
  compactAt?: number | null;
  /** What the last turn sent. */
  input?: number | null;
  /** How much of that the provider still knew. */
  cached?: number | null;
  /** What came back. */
  output?: number | null;
}

/** What the card shows. */
export interface ThreadPanelState {
  /** The chat is on this computer. */
  thisMachine: boolean;
  /** Editors here can open its folder. */
  reachable: boolean;
  /** The folder it works in; null for a chat without one. */
  folder?: string | null;
  /** The scripts of its project. */
  scripts: (PanelScript)[];
  /** The one a single press runs. */
  primary?: string | null;
  /** Null while nobody asked for them. */
  limits?: PanelLimits | null;
  /** Null before the first turn. */
  context?: PanelContext | null;
  /** The pull requests of the chat, the one it is about first. */
  pullRequests: (PanelPullRequest)[];
  /** The list the agent keeps for itself; empty while it has none. */
  tasks: (PanelTask)[];
}

/** One of the pull requests of a chat. */
export interface PanelPullRequest {
  /** Its number in the repository. */
  number: number;
  /** Its page. */
  url: string;
  /** Null until a server read it. */
  title?: string | null;
  /** How far it is. */
  state: PullRequestStatus;
  /** Null while nobody read them, or when it has none. */
  checks?: Checks | null;
  /** The server tells the chat what happens to it. */
  watched: boolean;
  /** Its server, like `github.com`; null for one that only belongs to the chat's branch. */
  host?: string | null;
  /** `owner/name`; null for one that only belongs to the chat's branch. */
  repository?: string | null;
}

/** How far the agent is with a task. */
export type PanelTaskProgress = "pending" | "running" | "done";

/** A task of the agent's own list. */
export interface PanelTask {
  /** Names it in the list. */
  id: string;
  /** What to do. */
  text: string;
  /** How far it is. */
  progress: PanelTaskProgress;
  /** How long a finished one took, in milliseconds. */
  took?: number | null;
}

/** A folder to go into. */
export interface NewProjectFolder {
  /** Its name. */
  name: string;
  /** Its path as the field shows it, ending in a separator. */
  path: string;
}

/** What is in a typed path. */
export interface NewProjectListing {
  /** The folders in it, or those whose name matches its last part. */
  folders: (NewProjectFolder)[];
  /** The folder above; null at the top. */
  up?: string | null;
  /** The folder is not there: adding it makes it. */
  missing: boolean;
}

/** A project that was just made. */
export interface NewProjectMade {
  /** Its id. */
  projectId: string;
  /** Its folder. */
  path: string;
  /** Why its repository has no first commit, if so. */
  problem?: string | null;
}

/** A repository on its way to a server. */
export interface ProjectClone {
  /** The project it becomes. */
  projectId: string;
  /** The name of the repository. */
  name: string;
  /** The folder it goes to. */
  path: string;
  /** How it stands. */
  state: ProjectCloneState;
  /** The step it is at, such as "Receiving objects · 40%", or why it failed. */
  detail?: string | null;
  /** Tells one attempt from the next. */
  startedAt: string;
}

/** How a clone stands. */
export type ProjectCloneState = "running" | "done" | "failed" | "cancelled";

/** A pull request before a chat starts on it. */
export interface FoundPullRequest {
  /** Its number on GitHub. */
  number: number;
  /** Its title. */
  title: string;
  /** The branch with its changes. */
  from: string;
  /** The branch it goes into. */
  into: string;
  /** Where it stands. */
  state: PullRequestStatus;
}

/** A checkout made for a pull request. */
export interface PullRequestCheckout {
  /** The branch it is on. */
  branch: string;
  /** Its own folder; null when the project's folder was switched to the branch. */
  worktreePath?: string | null;
  /** It has the newest commit of the pull request, as far as is known. */
  upToDate: boolean;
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
  /** Asks for the picture a project brings along, when that is open. */
  lookForPicture(project: string): Promise<void>;
  /** The picture of a project did not load. */
  pictureFailed(project: string): void;
  /** Lists by other choices from now on. */
  setOptions(options: SidebarOptions): void;
  /** Lists again because the time a summary named has come. */
  tick(): void;
  /** What a menu over these threads has to know; null when all of them are gone. */
  menu(chats: (SidebarChat)[]): SidebarMenu | null;
  /** Moves a thread to a project of its server. The conversation goes along, files stay in their folder. */
  moveToProject(server: string, thread: string, project: string): Promise<void>;
  /** The computers a thread could go on on, and why not on some of them. */
  places(server: string, thread: string): Promise<(import("./composer").ComposerHandoffPlace)[]>;
  /** Starts to move a thread to another computer, with its conversation and its files. */
  moveAway(server: string, thread: string, environment: string, project: string | null): Promise<void>;
  /** Makes a project of the folder in which a thread without one works. */
  becomeProject(server: string, thread: string): Promise<void>;
  /** The hover card of a thread; null when it is gone. */
  details(server: string, thread: string): SidebarDetails | null;
  /** The snooze menu of a server. `utc_offset` is in minutes. */
  snoozes(server: string, utcOffset: number, hour24: boolean): (SidebarSnooze)[];
  /** Does something with threads. The list shows it at once and takes back what is refused.
   *  `step` names it for `undo`. */
  run(chats: (SidebarChat)[], action: SidebarAction, step: number): Promise<void>;
  /** Takes back what a step did to these threads, exactly as it was before. */
  undo(step: number, chats: (SidebarChat)[]): Promise<void>;
  /** The chat to show once these left the list; null starts a new one. Ask before the action. */
  next(parked: (SidebarChat)[]): SidebarChat | null;
  /** Where a drop of one row on another would land; null where it would change nothing. */
  dropTarget(dragged: string, over: string, lower: boolean): SidebarDrop | null;
  /** Drops a row there. `step` names it for `undo`. */
  drop(dragged: string, over: string, lower: boolean, step: number): Promise<void>;
  /** The order of the projects after one was dropped on another, for `manualOrder`; null where it cannot go. */
  dropProject(dragged: string, over: string, lower: boolean): (string)[] | null;
  /** Whether every thread under a group's heading can be snoozed now. `key` is the row's. */
  canSnoozeGroup(key: string): boolean;
  /** Does something with the threads under a group's heading. `key` is the row's. */
  runGroup(key: string, verb: SidebarGroupVerb, until: number | null, step: number): Promise<void>;
  /** Gives a group a name and an icon; without one it has none. */
  editGroup(key: string, name: string, icon?: SidebarMark | null): Promise<void>;
  /** Why what was typed is no icon, in words; null when it is one. */
  iconProblem(icon: SidebarMark): string | null;
  /** The threads a query finds, best first, with what `search_messages` brought for it. */
  search(query: string): (SidebarHit)[];
  /** The threads with the latest activity, newest first. */
  recent(count: number): (SidebarHit)[];
  /** The thread of a project with the latest activity; null when it has none. */
  latest(project: string): SidebarChat | null;
  /** Keys of the projects a query finds, best first; all of them for an empty one. */
  searchProjects(query: string): (string)[];
  /** The places of the names a query finds, best first; all of them for an empty one. */
  rank(query: string, names: (SidebarName)[]): (number)[];
  /** Whether the servers have to be asked for a query. */
  searchesMessages(query: string): boolean;
  /** Asks every server for a query in its messages; then `search` knows them. False when a later search took its place. */
  searchMessages(query: string): Promise<boolean>;
  /** Keeps a project at the top on every server that has it, or lets it go. */
  setProjectPinned(key: string, pinned: boolean): Promise<void>;
}

/** Adds projects to a server. */
export interface NewProjectsModule {
  /** The server of this computer; null while it is not connected. */
  here(): string | null;
  /** Which of these paths of this computer are folders. */
  folders(paths: string[]): string[];
  /** The path to begin with: where the server keeps projects. */
  home(server: string): string;
  /** Where a new project goes; null while the server has not said. */
  newProjectsFolder(server: string): string | null;
  /** What is in the typed path on a server. */
  browse(server: string, path: string): Promise<NewProjectListing>;
  /** Adds a folder, which is made if it is missing, and gives the project's id. A folder that is a project already is not added twice. */
  addFolder(server: string, path: string): Promise<string>;
  /** Starts a clone into a folder of `into` and gives the id of its project. It goes on by itself; `ProjectClones` tells how far it is. */
  cloneRepository(server: string, repository: string, into: string): Promise<string>;
  /** Makes a new project with a Git repository of its own. */
  create(server: string, name: string): Promise<NewProjectMade>;
  /** Stops a clone. */
  cancelClone(server: string, project: string): Promise<void>;
  /** Clones again what failed or was stopped. */
  retryClone(server: string, project: string): Promise<void>;
  /** Takes a project whose clone did not end well off the list. */
  removeClone(server: string, project: string): Promise<void>;
}

/** One of the ways to reach a repository. */
export interface ElsewhereAddress {
  /** "SSH" or "HTTPS". */
  label: string;
  /** The address Git clones from. */
  address: string;
}

/** What adding a project to another server begins with. */
export interface ElsewhereStart {
  /** The name of the project. */
  name: string;
  /** The server it is on. */
  server: string;
  /** Its folder there. */
  folder: string;
  /** The address its folder was cloned from, without a login. */
  address: string;
  /** The ways to choose from; empty if only `address` is known. */
  ways: (ElsewhereAddress)[];
  /** The folder it gets on the other server. */
  into: string;
}

/** A file that Git ignores. */
export interface ElsewhereFile {
  /** Its path in the project. */
  path: string;
  /** How large it is. */
  size: string;
  /** It is too large to go along. */
  tooLarge: boolean;
  /** Nearly everyone wants it on the other computer. */
  wanted: boolean;
}

/** The files that Git ignores one by one. */
export interface ElsewhereFiles {
  files: (ElsewhereFile)[];
  /** There are more: a search finds them. */
  more: boolean;
}

/** How a project goes to another server. */
export interface ElsewhereChoice {
  /** The address to clone from. */
  address: string;
  /** The folder on the other server. */
  folder: string;
  /** The paths of the files that go along. */
  files: string[];
}

/** Adds a project of one server to another. */
export interface ElsewhereModule {
  /** What the dialog begins with. Null for a project without a Git remote. */
  start(server: string, project: string, to: string): ElsewhereStart | null;
  /** The files of a project that Git ignores one by one, or those whose path has `query` in it. Folders it ignores as a whole are left out. */
  files(server: string, project: string, query: string): Promise<ElsewhereFiles>;
  /** Reads the files, starts the clone and gives the id of its project. `bringFiles` then writes the files. */
  cloneTo(server: string, project: string, to: string, choice: ElsewhereChoice): Promise<string>;
  /** Writes the files of `cloneTo` as soon as the clone is done, and gives those that are not there with the reason. */
  bringFiles(server: string, project: string): Promise<string[]>;
}

/** Starts chats on pull requests. */
export interface PullRequestChatsModule {
  /** The pull request in what was typed or pasted: a number, its page on GitHub, or the command that checks it out. Null for anything else. */
  reference(typed: string): string | null;
  /** Looks a pull request up on GitHub. */
  find(server: string, project: string, reference: string): Promise<FoundPullRequest>;
  /** Checks a pull request out, in a worktree of its own or in the project's folder. */
  checkOut(server: string, project: string, reference: string, worktree: boolean): Promise<PullRequestCheckout>;
}

/** The card beside one chat. */
export class ThreadPanelFeed {
  constructor(_server: string, _thread?: string | null, _project?: string | null) {}
  /** What it shows. */
  now(): ThreadPanelState { return { thisMachine: true, reachable: true, scripts: [], pullRequests: [], tasks: [] }; }
  /** Hears every later state. */
  onChange(_listener: (state: ThreadPanelState) => void): () => void { return () => {}; }
  /** Works out again how fast the limits are used, because time has passed. */
  refresh() {}
  dispose() {}
}

/** How a chat came from another one. */
export type ThreadOriginKind = "sideChat" | "agent" | "fork" | "launched" | "workflow";

/** Where a chat came from. */
export interface ThreadOrigin {
  /** How it came from there. */
  kind: ThreadOriginKind;
  /** The chat, or the run of a workflow. */
  id: string;
  /** The server that has it, when it is another one. */
  server?: string | null;
  /** What it is called. */
  title: string;
  /** What the link to it says. */
  description: string;
}

/** Follows where one chat came from. */
export class ThreadOrigins {
  constructor(_server: string, _thread: string) {}
  /** Null for a chat that began by itself. */
  now(): ThreadOrigin | null { return null; }
  /** Hears every later state. */
  onChange(_listener: (origin: ThreadOrigin | null) => void): () => void { return () => {}; }
  dispose() {}
}

/** The clones of one server, until some time after they ended. */
export class ProjectClones {
  constructor(_server: string) {}
  /** The clones. */
  now(): ProjectClone[] { return []; }
  /** Hears every later state. */
  onChange(_listener: (clones: ProjectClone[]) => void): () => void { return () => {}; }
  dispose() {}
}

const none = () => () => {};
const done = async () => {};
const no = async (): Promise<never> => { throw new Error("Not connected to a server."); };
export const NewProjects: NewProjectsModule = {
  here: () => null, folders: () => [],
  home: () => "~/", newProjectsFolder: () => null, browse: no, addFolder: no, cloneRepository: no, create: no, cancelClone: no, retryClone: no, removeClone: no,
};
export const Elsewhere: ElsewhereModule = { start: () => null, files: no, cloneTo: no, bringFiles: async () => [] };
export const PullRequestChats: PullRequestChatsModule = { reference: () => null, find: no, checkOut: no };
export const Sidebar: SidebarModule = {
  keys: () => [], row: () => null, onChange: none, summary: () => ({ empty: "loading" }), onSummary: none, projects: () => [], onProjects: none,
  setOptions() {}, tick() {}, menu: () => null, details: () => null, snoozes: () => [], run: done, undo: done, next: () => null,
  dropTarget: () => null, drop: done, dropProject: () => null, canSnoozeGroup: () => false, runGroup: done, editGroup: done, iconProblem: () => null, lookForPicture: done, pictureFailed() {},
  search: () => [], recent: () => [], latest: () => null, searchProjects: () => [], rank: () => [], moveToProject: done, places: async () => [], moveAway: done, becomeProject: done, searchesMessages: () => false, searchMessages: async () => true, setProjectPinned: done,
};

// The chats, agents and servers beside a chat.
/** What a row of the family is. */
export type FamilyKind = "parent" | "parentAgent" | "fork" | "sideChat" | "transfer" | "agent" | "workflow" | "phase" | "member";

/** The color of a row's dot. */
export type FamilyTone = "busy" | "failed" | "done" | "quiet";

/** What the Stop of a row ends. */
export type FamilyStop = "agent" | "workflow";

/** Where an agent works, when that differs from its chat. */
export interface FamilyPlace {
  /** "Project", "Branch" or "Worktree". */
  label: string;
  value: string;
}

/** A chat or an agent that belongs to a chat. */
export interface FamilyRow {
  /** The same for as long as the row lives. */
  key: string;
  /** How far it is indented. */
  depth: number;
  kind: FamilyKind;
  /** The chat a press opens; null when there is none. */
  thread?: string | null;
  /** The server of that chat, when it is not the one of the chat it belongs to. */
  server?: string | null;
  /** The name of the other computer on which an agent works. */
  computer?: string | null;
  title: string;
  /** Whose agent it is. */
  provider?: Provider | null;
  /** "Running", "Done". */
  status: string;
  tone: FamilyTone;
  /** "Needs approval" or "Needs input". */
  attention?: string | null;
  /** Since when it works, in epoch milliseconds. */
  started?: number | null;
  /** Until when it worked; null while it does. */
  ended?: number | null;
  /** Its answer comes from an earlier run of the workflow. */
  cached: boolean;
  updated?: number | null;
  /** How many agents it started itself. */
  children: number;
  /** The end of its work or its result, on one line. */
  detail?: string | null;
  branch?: string | null;
  model?: string | null;
  effort?: string | null;
  places: FamilyPlace[];
  /** For a workflow or a phase: what is below it shows. */
  open?: boolean | null;
  /** For a phase: how many of its agents are done. */
  settled: number;
  /** For a phase: how many agents it has. */
  members: number;
  /** Null when it cannot be stopped from here. */
  stops?: FamilyStop | null;
}

/** Merges a fork back into the chat it came from. */
export interface FamilyMerge {
  /** The chat it came from. */
  thread: string;
  /** Its title, when it is known here. */
  title?: string | null;
  /** A turn of the fork is complete, so it can be merged. */
  ready: boolean;
}

/** What belongs to a chat. */
export interface ChatFamily {
  /** The chat it came from and its forks. */
  chats: FamilyRow[];
  /** Agents that work, wait or can go on. */
  active: FamilyRow[];
  /** Agents that are done. */
  previous: FamilyRow[];
  sideChats: FamilyRow[];
  /** How many agents work. */
  running: number;
  runningSideChats: number;
  merge?: FamilyMerge | null;
  /** The agent's process can be let go; the next message starts it again. */
  canDisconnect: boolean;
  /** The tab Subagents has something to show. */
  hasAgents: boolean;
  /** The server has more about some rows: call `complete`. */
  incomplete: boolean;
}

/** The tab Subagents as a whole. */
export interface AgentsSummary {
  /** "2 working · 5 done". */
  text: string;
  /** How many agents there are. */
  total: number;
  /** The server has more about some rows: call `complete`. */
  incomplete: boolean;
}

/** A chat that belongs to another one, as the tab with it shows it. */
export interface SideThread {
  /** As the chat it belongs to would list it. */
  row: FamilyRow;
  /** The chat it belongs to. */
  parent: string;
  parentTitle?: string | null;
  /** Somebody wrote in it. */
  used: boolean;
}

/** A server that a terminal or the agent of the chat started. */
export interface DevServer {
  /** The same for as long as it runs. */
  key: string;
  /** Where it listens. */
  port: number;
  /** Its address on that computer. */
  url: string;
  /** The program behind it. */
  process?: string | null;
  /** The agent started it; otherwise it runs in a terminal. */
  byAgent: boolean;
  /** The process to stop; null when it cannot be stopped from here. */
  pid?: number | null;
}

/** The servers of one chat. */
/** What is new about a program. */
export type AgentNewsKind = "updating" | "failed" | "unchanged" | "updated" | "required" | "available";

/** One thing that is new about a program. */
export interface AgentNews {
  /** The same for as long as it says the same. */
  key: string;
  /** The program on its server, the same in all news about it. */
  about: string;
  kind: AgentNewsKind;
  provider: Provider;
  /** The server's name; null when there is only one. */
  serverLabel?: string | null;
  /** The version to go to. */
  version?: string | null;
  /** What the server says about it. */
  message?: string | null;
}

export const AgentProgramNews = {
  now: (): AgentNews[] => [],
  onChange: (_listener: (news: AgentNews[]) => void) => () => {},
};

/** The terminals of a chat in which a program runs. */
export interface BusyTerminals {
  thread: string;
  /** Their ids, never empty. */
  terminals: string[];
}

export class BusyTerminalFeed {
  constructor(_server: string) {}
  now(): BusyTerminals[] { return []; }
  onChange(_listener: (chats: BusyTerminals[]) => void): () => void { return () => {}; }
  dispose() {}
}

export class DevServers {
  constructor(_server: string, _thread: string) {}
  now(): DevServer[] { return []; }
  onChange(_listener: (servers: DevServer[]) => void): () => void { return () => {}; }
  dispose() {}
  static openHere(_server: string, _url: string): Promise<string> { return no(); }
  static closeHere(_server: string, _port: number) {}
  static stop(_server: string, _pid: number, _port: number): Promise<void> { return no(); }
}

/** Processors, memory or disk of a computer. */
export interface LoadRow {
  /** Such as "Memory". */
  label: string;
  /** Percent in use; null where it is not measured. */
  used?: number | null;
  /** Null while work is not held up. */
  tone?: LimitTone | null;
  /** Such as "24.0 GB / 32.0 GB". */
  value: string;
  /** What it means, in lines. */
  hint: string[];
}

/** The load of one computer. */
export class MachineLoad {
  constructor(_server: string) {}
  now(): LoadRow[] { return []; }
  onChange(_listener: (rows: LoadRow[]) => void): () => void { return () => {}; }
  measure() {}
  dispose() {}
}

/** What a computer is short of. */
export type Shortage = "memory" | "disk" | "cpu" | "io";

/** A warning that is hidden on this device. */
export interface HiddenWarning {
  server: string;
  kind: Shortage;
  since?: number | null;
  until?: number | null;
}

/** One problem and what it means. */
export interface WarningProblem {
  title: string;
  text: string;
}

/** One of the largest agents of a computer. */
export interface WarningAgent {
  /** Its chat; null for a process that several chats share. */
  thread?: string | null;
  name: string;
  usage: string;
}

/** A computer that needs attention. */
export interface WarningMachine {
  server: string;
  label: string;
  /** Everything it is short of. */
  problems: string;
  agents: WarningAgent[];
  canStop: boolean;
}

/** What the notice about the computers says. */
export interface MachineWarning {
  title: string;
  problems: WarningProblem[];
  machines: WarningMachine[];
  /** It can be hidden until the problem ends. */
  ends: boolean;
}

/** A chat whose agent is among the largest on a computer that is short. */
export interface HeavyThread {
  server: string;
  thread: string;
  note: string;
}

/** What came of ending an agent, when there is something to say. */
export interface ForcedStop {
  title: string;
  text?: string | null;
}

/** The notice about computers that are short of memory, disk or processors. */
export const MachineWarnings = {
  now: (): MachineWarning | null => null,
  onChange: (_listener: (warning: MachineWarning | null | undefined) => void) => () => {},
  heavy: (): HeavyThread[] => [],
  onHeavy: (_listener: (threads: HeavyThread[]) => void) => () => {},
  setHidden: (_hidden: HiddenWarning[]) => {},
  hide: (_until?: number | null): HiddenWarning[] => [],
  tick: () => {},
  forceStop: (_server: string, _thread: string): Promise<ForcedStop | null> => no(),
};

/** The chats and agents beside one chat. */
export class FamilyFeed {
  constructor(_server: string, _thread: string) {}
  now(): ChatFamily { return { chats: [], active: [], previous: [], sideChats: [], running: 0, runningSideChats: 0, canDisconnect: false, hasAgents: false, incomplete: false }; }
  onChange(_listener: (state: ChatFamily) => void): () => void { return () => {}; }
  complete(): Promise<void> { return no(); }
  toggle(_key: string, _open: boolean) {}
  stop(_key: string): Promise<void> { return no(); }
  mergeBack(): Promise<void> { return no(); }
  disconnect(): Promise<void> { return no(); }
  static restart(_server: string, _thread: string): Promise<void> { return no(); }
  dispose() {}
}

/** The agents a chat started, for the tab Subagents. */
export class AgentsFeed {
  constructor(_server: string, _thread: string) {}
  keys(): string[] { return []; }
  row(_key: string): FamilyRow | null { return null; }
  onChange(_listener: (change: ListChange) => void): () => void { return () => {}; }
  summary(): AgentsSummary { return { text: "", total: 0, incomplete: false }; }
  onSummary(_listener: (summary: AgentsSummary) => void): () => void { return () => {}; }
  complete(): Promise<void> { return no(); }
  toggle(_key: string, _open: boolean) {}
  stop(_key: string): Promise<void> { return no(); }
  dispose() {}
}

/** Follows what a chat is to the one it belongs to. */
export class SideThreadFeed {
  constructor(_server: string, _thread: string) {}
  now(): SideThread | null { return null; }
  onChange(_listener: (state: SideThread | null) => void): () => void { return () => {}; }
  stop(): Promise<void> { return no(); }
  dispose() {}
}
