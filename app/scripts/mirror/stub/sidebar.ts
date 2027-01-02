// The sidebar's part of the stand-in: types as in ext/vanish-native/src/{sidebar*,thread_panel,new_project,pull_request}.rs,
// and modules without threads. The screens under test bring their own data.
import type { Checks, ListChange, Provider, PullRequestStatus } from "./types";

export interface SidebarChat {
  server: string;
  thread: string;
}

export type SidebarSection = "pinned" | "active" | "working" | "snoozed" | "settled";

type SidebarLook = "card" | "slim" | "folder" | "member";

export type SidebarStatus = "none" | "connecting" | "reconnecting" | "offline" | "preparing" | "working" | "goal" | "waiting" | "approval" | "input" | "action" | "limited" | "failed" | "woke" | "done";

export interface SidebarPullRequest {
  number: number;
  url: string;
  state?: PullRequestStatus | null;
  checks?: Checks | null;
}

export interface SidebarThread {
  finished: boolean;
  branch?: string | null;
  server: string;
  thread: string;
  look: SidebarLook;
  section: SidebarSection;
  title: string;
  retitling: boolean;
  project?: string | null;
  projectTitle?: string | null;
  serverLabel: string;
  thisMachine: boolean;
  inWorktree: boolean;
  providers: (Provider)[];
  status: SidebarStatus;
  statusSince?: number | null;
  recedes: boolean;
  time?: number | null;
  wakesAt?: number | null;
  waitsForPullRequest: boolean;
  note?: string | null;
  pinned: boolean;
  pullRequest?: SidebarPullRequest | null;
  pullRequests: number;
  subagents: number;
  open: boolean;
  canSnooze: boolean;
  group?: string | null;
  lastInGroup: boolean;
  started: boolean;
}

export interface SidebarWorkspace {
  collapseKey: string;
  collapsed: boolean;
  activity: SidebarActivity;
  workspace: string;
  project: string;
  server: string;
  projectId: string;
  path: string;
  primary: boolean;
  name: string;
  branch?: string | null;
  below?: string | null;
  serverLabel: string;
  thisMachine: boolean;
  threads: (SidebarChat)[];
  status: SidebarStatus;
  time?: number | null;
  pullRequest?: SidebarPullRequest | null;
  pullRequests: number;
  opens?: SidebarChat | null;
  open: boolean;
  pinned: boolean;
}

export interface SidebarFold {
  collapseKey: string;
  collapsed: boolean;
  count: number;
  hidden: (SidebarAlike)[];
}

interface SidebarAlike {
  status: SidebarStatus;
  count: number;
  providers: (Provider)[];
}

export interface SidebarMark {
  kind: SidebarMarkKind;
  value: string;
  color?: string | null;
}

type SidebarMarkKind = "lucide" | "emoji" | "monogram";

export interface SidebarGroup {
  group: string;
  collapseKey: string;
  section: SidebarSection;
  name: string;
  icon?: SidebarMark | null;
  members: (SidebarChat)[];
  partial: boolean;
  collapsed: boolean;
  active: boolean;
  status: SidebarStatus;
  wakesAt?: number | null;
}

export interface SidebarFolder {
  project: string;
  title: string;
  pinned: boolean;
  scratch: boolean;
  git: boolean;
  collapsed: boolean;
  count: number;
  status: SidebarStatus;
}

type SidebarShelfKind = "working" | "snoozed" | "settled";

export interface SidebarShelf {
  section: SidebarShelfKind;
  count: number;
  open: boolean;
  first: boolean;
}

export interface SidebarMore {
  worktrees: boolean;
  total: number;
  hidden: SidebarActivity;
  place?: string | null;
  count: number;
  less: boolean;
}

export interface SidebarDraft {
  draft: string;
  server: string;
  projectId?: string | null;
  project?: string | null;
  preview: string;
  open: boolean;
}

type SidebarRowKind = "projects" | "folder" | "workspace" | "fold" | "thread" | "group" | "shelf" | "more" | "draft" | "divider";

export type SidebarCardPart = "top" | "middle" | "bottom" | "whole";

export interface SidebarRow {
  kind: SidebarRowKind;
  jump?: number | null;
  depth: number;
  card?: SidebarCardPart | null;
  workspace?: SidebarWorkspace | null;
  fold?: SidebarFold | null;
  thread?: SidebarThread | null;
  group?: SidebarGroup | null;
  folder?: SidebarFolder | null;
  shelf?: SidebarShelf | null;
  more?: SidebarMore | null;
  draft?: SidebarDraft | null;
}

type SidebarEmpty = "loading" | "noProjects" | "noThreads" | "noneInScope" | "noneActiveInScope" | "noneOnServers";

export interface SidebarActivity {
  waiting: number;
  running: number;
  failed: number;
  unread: number;
  total: number;
}

export interface SidebarSummary {
  activity: SidebarActivity;
  empty?: SidebarEmpty | null;
  changesAt?: number | null;
}

interface SidebarMember {
  server: string;
  id: string;
  path: string;
}

export interface SidebarProject {
  hint?: string | null;
  chatCount?: number | null;
  key: string;
  title: string;
  members: (SidebarMember)[];
  pinned: boolean;
  icon?: SidebarMark | null;
  picture?: string | null;
  pictureOpen: boolean;
}

type SidebarProjectOrder = "updated" | "created" | "manual";

export type SidebarGrouping = "repository" | "repositoryPath" | "separate";

interface SidebarUnsent {
  key: string;
  server: string;
  projectId?: string | null;
  worktree?: string | null;
  newWorktree: boolean;
  preview: string;
  createdAt: number;
}

export interface SidebarGroupingRule {
  checkout: string;
  grouping: SidebarGrouping;
}

export type SidebarFilter = "waiting" | "running" | "failed" | "unread" | "history";

export interface SidebarOptions {
  phone: boolean;
  compact: boolean;
  filter?: SidebarFilter | null;
  openedWorkspaces: string[];
  open?: SidebarChat | null;
  openDraft?: string | null;
  scope: (string)[];
  hiddenServers: (string)[];
  workingOpen: boolean;
  snoozedOpen: boolean;
  settledOpen: boolean;
  settledShown: number;
  toggledGroups: (string)[];
  byProject: boolean;
  projectOrder: SidebarProjectOrder;
  manualOrder: (string)[];
  collapsedProjects: (string)[];
  workspaceOrder: (string)[];
  expanded: (string)[];
  workingShelf: boolean;
  grouping: SidebarGrouping;
  groupingRules: (SidebarGroupingRule)[];
  drafts: (SidebarUnsent)[];
}

export interface SidebarSnooze {
  label: string;
  when: string;
  until: number;
}

interface SidebarGroupChoice {
  id: string;
  name: string;
}

export interface SidebarMenu {
  count: number;
  pinned: number;
  settled: number;
  snoozed: number;
  running: number;
  canSnooze: boolean;
  untilPullRequest?: number | null;
  canMarkUnread: number;
  retitling: number;
  grouped: number;
  watching: number;
  groups?: (SidebarGroupChoice)[] | null;
  title: string;
  branch?: string | null;
  path?: string | null;
  worktree?: string | null;
  autoSettles: boolean;
  canMove: boolean;
  canMoveAway: boolean;
  moveAfterRun?: string | null;
  releaseAfterRun?: string | null;
  canBecomeProject: boolean;
}

type SidebarProblem = "limit" | "error";

export interface SidebarDetails {
  title: string;
  project?: string | null;
  projectTitle?: string | null;
  server: string;
  thisMachine: boolean;
  branch?: string | null;
  worktree?: string | null;
  provider?: Provider | null;
  model?: string | null;
  account?: string | null;
  earlier: (string)[];
  problem?: SidebarProblem | null;
  pullRequests: (SidebarPullRequest)[];
}

export type SidebarVerb = "pin" | "unpin" | "settle" | "unsettle" | "snooze" | "wake" | "dismissWoke" | "markUnread" | "rename" | "retitle" | "archive" | "unarchive" | "delete" | "group" | "ungroup" | "autoSettle" | "neverSettle";

export interface SidebarAction {
  verb: SidebarVerb;
  until?: number | null;
  title?: string | null;
  group?: string | null;
  name?: string | null;
}

type SidebarDropVerb = "none" | "pin" | "unpin" | "settle" | "unsettle" | "wake";

export interface SidebarDrop {
  before?: string | null;
  verb: SidebarDropVerb;
}

export type SidebarGroupVerb = "pin" | "settle" | "snooze" | "wake" | "dissolve";

interface SidebarPart {
  text: string;
  hit: boolean;
}

export interface SidebarHit {
  branch?: string | null;
  provider?: Provider | null;
  serverLabel: string;
  server: string;
  thread: string;
  title: string;
  project?: string | null;
  projectTitle?: string | null;
  settled: boolean;
  time?: number | null;
  pullRequest?: number | null;
  excerpt: (SidebarPart)[];
  find?: string | null;
  message?: string | null;
}

export interface SidebarName {
  name: string;
  words: (string)[];
}

type PanelScriptIcon = "play" | "test" | "lint" | "configure" | "build" | "debug";

export interface PanelScript {
  id: string;
  name: string;
  command: string;
  icon: PanelScriptIcon;
  onWorktree: boolean;
  stopOnSettle: boolean;
  preview?: string | null;
}

type LimitPace = "ahead" | "on" | "under";

export type LimitTone = "warning" | "error";

export interface PanelLimit {
  id: string;
  label: string;
  left: number;
  timeLeft?: number | null;
  pace?: LimitPace | null;
  tone?: LimitTone | null;
  resetsAt?: number | null;
}

export interface PanelLimits {
  provider?: Provider | null;
  label: string;
  limits: (PanelLimit)[];
  summary: (number)[];
  more: number;
  weekly: boolean;
  notice?: string | null;
}

export interface PanelContext {
  used: number;
  max?: number | null;
  percent?: number | null;
  input?: number | null;
  cached?: number | null;
  output?: number | null;
}

export interface ThreadPanelState {
  thisMachine: boolean;
  reachable: boolean;
  folder?: string | null;
  scripts: (PanelScript)[];
  primary?: string | null;
  limits?: PanelLimits | null;
  context?: PanelContext | null;
  pullRequests: (PanelPullRequest)[];
  tasks: (PanelTask)[];
}

export interface PanelPullRequest {
  number: number;
  url: string;
  title?: string | null;
  state: PullRequestStatus;
  checks?: Checks | null;
  watched: boolean;
  host?: string | null;
  repository?: string | null;
}

type PanelTaskProgress = "pending" | "running" | "done";

export interface PanelTask {
  id: string;
  text: string;
  progress: PanelTaskProgress;
  took?: number | null;
}

interface NewProjectFolder {
  name: string;
  path: string;
}

export interface NewProjectListing {
  folders: (NewProjectFolder)[];
  up?: string | null;
  missing: boolean;
}

interface NewProjectMade {
  projectId: string;
  path: string;
  problem?: string | null;
}

export interface ProjectClone {
  projectId: string;
  name: string;
  path: string;
  state: ProjectCloneState;
  detail?: string | null;
  startedAt: string;
}

type ProjectCloneState = "running" | "done" | "failed" | "cancelled";

export interface FoundPullRequest {
  number: number;
  title: string;
  from: string;
  into: string;
  state: PullRequestStatus;
}

interface PullRequestCheckout {
  branch: string;
  worktreePath?: string | null;
  upToDate: boolean;
}

export interface SidebarDestination { chat?: SidebarChat | null; draft?: string | null }
export type SidebarDirection = "home" | "end" | "up" | "down" | "parent";

interface SidebarModule {
  keys(): (string)[];
  row(key: string): SidebarRow | null;
  jump(number: number): SidebarDestination | null;
  step(previous: boolean): SidebarDestination | null;
  focus(key: string, direction: SidebarDirection): string | null;
  threadRange(from: string, to: string): string[];
  onChange(listener: (value: ListChange) => void): () => void;
  summary(): SidebarSummary;
  onSummary(listener: (value: SidebarSummary) => void): () => void;
  projects(): (SidebarProject)[];
  project(key: string): SidebarProject | null;
  onProjects(listener: (value: ListChange) => void): () => void;
  lookForPicture(project: string): Promise<void>;
  pictureFailed(project: string): void;
  setOptions(options: SidebarOptions): void;
  tick(): void;
  menu(chats: (SidebarChat)[]): SidebarMenu | null;
  releaseSession(chat: SidebarChat, after: string): Promise<void>;
  moveToProject(server: string, thread: string, project: string): Promise<void>;
  places(server: string, thread: string, listener: (review: import("./composer").ComposerHandoffAsk) => void, run?: string | null): () => void;
  moveAway(server: string, thread: string, selection: string, stopFirst?: boolean | null, continuationPrompt?: string | null, previewRevision?: string | null): Promise<void>;
  becomeProject(server: string, thread: string): Promise<void>;
  details(server: string, thread: string): SidebarDetails | null;
  snoozes(server: string, utcOffset: number, hour24: boolean): (SidebarSnooze)[];
  run(chats: (SidebarChat)[], action: SidebarAction, step: number): Promise<void>;
  undo(step: number, chats: (SidebarChat)[]): Promise<void>;
  next(parked: (SidebarChat)[]): SidebarChat | null;
  dropTarget(dragged: string, over: string, lower: boolean): SidebarDrop | null;
  drop(dragged: string, over: string, lower: boolean, step: number): Promise<void>;
  dropProject(dragged: string, over: string, lower: boolean): (string)[] | null;
  dropWorkspace(dragged: string, over: string, lower: boolean): (string)[] | null;
  canSnoozeGroup(key: string): boolean;
  runGroup(key: string, verb: SidebarGroupVerb, until: number | null, step: number): Promise<void>;
  editGroup(key: string, name: string, icon?: SidebarMark | null): Promise<void>;
  iconProblem(icon: SidebarMark): string | null;
  search(query: string): (SidebarHit)[];
  recent(count: number): (SidebarHit)[];
  latest(project: string): SidebarChat | null;
  searchProjects(query: string): (string)[];
  rank(query: string, names: (SidebarName)[]): (number)[];
  searchesMessages(query: string): boolean;
  searchMessages(query: string): Promise<boolean>;
  setProjectPinned(key: string, pinned: boolean): Promise<void>;
}

interface NewProjectsModule {
  here(): string | null;
  folders(paths: string[]): string[];
  home(server: string): string;
  newProjectsFolder(server: string): string | null;
  browse(server: string, path: string): Promise<NewProjectListing>;
  addFolder(server: string, path: string): Promise<string>;
  cloneRepository(server: string, repository: string, into: string): Promise<string>;
  create(server: string, name: string): Promise<NewProjectMade>;
  cancelClone(server: string, project: string): Promise<void>;
  retryClone(server: string, project: string): Promise<void>;
  removeClone(server: string, project: string): Promise<void>;
}

interface ElsewhereAddress {
  label: string;
  address: string;
}

export interface ElsewhereStart {
  name: string;
  server: string;
  folder: string;
  address: string;
  ways: (ElsewhereAddress)[];
  into: string;
}

interface ElsewhereFile {
  path: string;
  size: string;
  tooLarge: boolean;
  wanted: boolean;
}

export interface ElsewhereFiles {
  files: (ElsewhereFile)[];
  more: boolean;
}

interface ElsewhereChoice {
  address: string;
  folder: string;
  files: string[];
}

interface ElsewhereModule {
  start(server: string, project: string, to: string): ElsewhereStart | null;
  files(server: string, project: string, query: string): Promise<ElsewhereFiles>;
  cloneTo(server: string, project: string, to: string, choice: ElsewhereChoice): Promise<string>;
  bringFiles(server: string, project: string): Promise<string[]>;
}

interface PullRequestChatsModule {
  reference(typed: string): string | null;
  find(server: string, project: string, reference: string): Promise<FoundPullRequest>;
  checkOut(server: string, project: string, reference: string, worktree: boolean): Promise<PullRequestCheckout>;
}

export class ThreadPanelFeed {
  constructor(_server: string, _thread?: string | null, _project?: string | null) {}
  now(): ThreadPanelState { return { thisMachine: true, reachable: true, scripts: [], pullRequests: [], tasks: [] }; }
  onChange(_listener: (state: ThreadPanelState) => void): () => void { return () => {}; }
  refresh() {}
  dispose() {}
}

type ThreadOriginKind = "side" | "subagent" | "fork" | "launched" | "workflow";

export interface ThreadOrigin {
  kind: ThreadOriginKind;
  id: string;
  server?: string | null;
  title: string;
  description: string;
}

export class ThreadOrigins {
  constructor(_server: string, _thread: string) {}
  now(): ThreadOrigin | null { return null; }
  onChange(_listener: (origin: ThreadOrigin | null) => void): () => void { return () => {}; }
  dispose() {}
}

export class ProjectClones {
  constructor(_server: string) {}
  now(): ProjectClone[] { return []; }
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
  jump: () => null, step: () => null, focus: () => null, threadRange: () => [],
  keys: () => [], row: () => null, onChange: none, summary: () => ({ empty: "loading", activity: { total: 0, waiting: 0, running: 0, failed: 0, unread: 0 } }), onSummary: none, projects: () => [], project: () => null, onProjects: none,
  setOptions() {}, tick() {}, menu: () => null, releaseSession: done, details: () => null, snoozes: () => [], run: done, undo: done, next: () => null,
  dropTarget: () => null, drop: done, dropProject: () => null, dropWorkspace: () => null, canSnoozeGroup: () => false, runGroup: done, editGroup: done, iconProblem: () => null, lookForPicture: done, pictureFailed() {},
  search: () => [], recent: () => [], latest: () => null, searchProjects: () => [], rank: () => [], moveToProject: done, places: (_server, _thread, next) => { next({ checking: false, places: [] }); return () => {}; }, moveAway: done, becomeProject: done, searchesMessages: () => false, searchMessages: async () => true, setProjectPinned: done,
};

export type FamilyKind = "parent" | "parentAgent" | "fork" | "sideChat" | "transfer" | "agent" | "started" | "workflow" | "phase" | "member";

export type FamilyTone = "busy" | "failed" | "done" | "quiet";

type FamilyStop = "agent" | "workflow";

interface FamilyPlace {
  label: string;
  value: string;
}

export interface FamilyRow {
  key: string;
  depth: number;
  kind: FamilyKind;
  thread?: string | null;
  server?: string | null;
  computer?: string | null;
  title: string;
  provider?: Provider | null;
  status: string;
  tone: FamilyTone;
  attention?: string | null;
  started?: number | null;
  ended?: number | null;
  cached: boolean;
  updated?: number | null;
  children: number;
  detail?: string | null;
  branch?: string | null;
  role?: string | null;
  usage?: string | null;
  model?: string | null;
  effort?: string | null;
  places: FamilyPlace[];
  open?: boolean | null;
  settled: number;
  members: number;
  stops?: FamilyStop | null;
}

interface FamilyMerge {
  thread: string;
  title?: string | null;
  ready: boolean;
}

export interface ChatFamily {
  chats: FamilyRow[];
  active: FamilyRow[];
  previous: FamilyRow[];
  sideChats: FamilyRow[];
  running: number;
  runningSideChats: number;
  merge?: FamilyMerge | null;
  canDisconnect: boolean;
  hasAgents: boolean;
  incomplete: boolean;
}

export interface AgentsSummary {
  text: string;
  total: number;
  incomplete: boolean;
}

export interface AgentsAtWork {
  known: boolean;
  rows: FamilyRow[];
}

export interface SideThread {
  row: FamilyRow;
  parent: string;
  used: boolean;
}

export interface DevServer {
  key: string;
  port: number;
  url: string;
  process?: string | null;
  byAgent: boolean;
  pid?: number | null;
}

export type AgentNewsKind = "updating" | "failed" | "unchanged" | "updated" | "required" | "available";

export interface AgentNews {
  key: string;
  about: string;
  kind: AgentNewsKind;
  provider: Provider;
  serverLabel?: string | null;
  version?: string | null;
  message?: string | null;
}

export const AgentProgramNews = {
  now: (): AgentNews[] => [],
  onChange: (_listener: (news: AgentNews[]) => void) => () => {},
};

export interface BusyTerminals {
  thread: string;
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

export interface LoadRow {
  label: string;
  used?: number | null;
  tone?: LimitTone | null;
  value: string;
  hint: string[];
}

export class MachineLoad {
  constructor(_server: string) {}
  now(): LoadRow[] { return []; }
  onChange(_listener: (rows: LoadRow[]) => void): () => void { return () => {}; }
  measure() {}
  dispose() {}
}

type Shortage = "memory" | "disk" | "cpu" | "io";

export interface HiddenWarning {
  server: string;
  kind: Shortage;
  since?: number | null;
  until?: number | null;
}

interface WarningProblem {
  title: string;
  text: string;
}

interface WarningAgent {
  thread?: string | null;
  name: string;
  usage: string;
}

interface WarningMachine {
  server: string;
  label: string;
  problems: string;
  agents: WarningAgent[];
}

export interface MachineWarning {
  title: string;
  problems: WarningProblem[];
  machines: WarningMachine[];
  ends: boolean;
}

interface HeavyThread {
  server: string;
  thread: string;
  note: string;
}

export interface ForcedStop {
  title: string;
  text?: string | null;
}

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

export class AgentsAtWorkFeed {
  constructor(_server: string, _thread: string) {}
  now(): AgentsAtWork { return { known: false, rows: [] }; }
  onChange(_listener: (state: AgentsAtWork) => void): () => void { return () => {}; }
  stop(_key: string): Promise<void> { return no(); }
  dispose() {}
}

export class SideThreadFeed {
  constructor(_server: string, _thread: string) {}
  now(): SideThread | null { return null; }
  onChange(_listener: (state: SideThread | null) => void): () => void { return () => {}; }
  stop(): Promise<void> { return no(); }
  dispose() {}
}
