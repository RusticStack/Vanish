// Stand-in for the chat's part of the native module: its types as nsh writes them, and invented rows.
import type { ListChange, Provider } from "./types";

export interface ChatRow {
  key: string;
  gap: number;
  body: ChatRowBody;
}
export type ChatRowBody = { kind: "user"; data: ChatPrompt } | { kind: "answer"; data: ChatAnswer } | { kind: "answerMeta"; data: ChatAnswerMeta } | { kind: "sent"; data: ChatSent } | { kind: "script"; data: ChatScript } | { kind: "work"; data: ChatWork } | { kind: "live"; data: ChatLive } | { kind: "group"; data: ChatGroup } | { kind: "failure"; data: ChatFailure } | { kind: "thinking"; data: ChatThinking } | { kind: "working"; data: ChatWorking } | { kind: "images"; data: ChatImages } | { kind: "turnFold"; data: ChatFold } | { kind: "attemptFold"; data: ChatFold } | { kind: "marker"; data: ChatMarker } | { kind: "agents"; data: ChatAgents } | { kind: "plan"; data: ChatPlan } | { kind: "page"; data: ChatPage } | { kind: "app"; data: ChatApp } | { kind: "setup"; data: ChatSetup };
export type ChatIcon = "app-window" | "arrow-right-left" | "bot" | "brain" | "check" | "circle-alert" | "circle-stop" | "code-2" | "eraser" | "eye" | "git-fork" | "git-pull-request" | "globe" | "hammer" | "key-round" | "list-todo" | "message-circle" | "message-square" | "minimize-2" | "monitor-up" | "search" | "smartphone" | "square-pen" | "terminal" | "wrench" | "x" | "zap";
export interface ChatTime {
  short: string;
  full: string;
}
export interface ChatLink {
  server?: string | null;
  thread: string;
  title?: string | null;
}
export type ChatAuthor = "you" | "agent" | "vanish" | "automation";
export interface ChatFile {
  id: string;
  name: string;
  mime: string;
  kind: ChatFileKind;
  size: string;
  pasted?: boolean;
  shot?: ChatShot | null;
}
export interface ChatShot { app: string; window: string; icon?: string | null; text?: string | null; tree: boolean; read: boolean }
export type ChatFileKind = "image" | "video" | "audio" | "file";
export interface ChatDelivery {
  steer: boolean;
  note?: string | null;
  failed: boolean;
  hint: string;
}
export interface ChatPrompt {
  task?: string | null;
  id: string;
  author: ChatAuthor;
  sender?: ChatLink | null;
  text: string;
  summary: string;
  files: (ChatFile)[];
  contexts: (ChatPromptContext)[];
  time: ChatTime;
  delivery?: ChatDelivery | null;
  rewindTo?: number | null;
  modelSwitch?: string | null;
  fresh: boolean;
  groupedWithNext: boolean;
  groupedWithPrevious: boolean;
}
export interface ChatAnswer {
  id: string;
  text: string;
  streaming: boolean;
  empty: boolean;
  sizes: (ChatSize)[];
  meta?: ChatAnswerMeta | null;
}
export interface ChatSize {
  at: string;
  width: number;
  height: number;
}
export interface ChatAnswerMeta {
  id: string;
  badge?: string | null;
  time?: ChatTime | null;
  canCopy: boolean;
  forkRun?: string | null;
  forkChat?: string | null;
  canReply: boolean;
}
export interface ChatSent {
  text: string;
}
export interface ChatWork {
  lines: (ChatLine)[];
  grouped: boolean;
  thoughts: boolean;
  thinking: boolean;
}
export interface ChatLogo {
  url: string;
  dark?: string | null;
}
export type ChatLineLook = "quiet" | "failedCall" | "notice" | "warning" | "error";
export interface ChatLine {
  id: string;
  label: string;
  icon: ChatIcon;
  logo?: ChatLogo | null;
  look: ChatLineLook;
  answer?: string | null;
  time?: ChatTime | null;
  expandable: boolean;
  open: boolean;
  detail?: ChatDetail | null;
  link?: string | null;
  chats: (ChatLink)[];
  beforeChats?: string | null;
  agent?: ChatAgent | null;
  signIn?: ChatSignIn | null;
}
export interface ChatSignIn { server: string; icon?: string | null; place: string; requested: boolean }
export type ChatWithoutSignIn = "turnOff" | "isOff" | "doNotAsk" | "nothing";
export interface ChatFailure {
  label: string;
  message?: string | null;
  limit: boolean;
  time: ChatTime;
  verifyUrl?: string | null;
  retryRun?: string | null;
}
/** The script of an agent's workflow. */
export interface ChatScript { id: string; text: string; modelSwitch: string | null; fresh: boolean }

export interface ChatTakenBack { text: string; parts: string[]; kept: string[] }

export interface ChatLive {
  group: string;
  label: string;
  spoken: string;
  icon: ChatIcon;
  logo?: ChatLogo | null;
  failed: boolean;
  active: boolean;
  open: boolean;
  thought?: string | null;
}
export interface ChatGroup {
  group: string;
  label: string;
  icon: ChatIcon;
  logo?: ChatLogo | null;
  time: ChatTime;
  failed: boolean;
  open: boolean;
}
export interface ChatThinking {
  label?: string | null;
  preview?: string | null;
  group?: string | null;
  open: boolean;
}
export interface ChatWorking {
  startedAt?: number | null;
  compacting: boolean;
  preparing: boolean;
  setup?: ChatSetup | null;
  agents?: number | null;
  group?: string | null;
  open: boolean;
}
export interface ChatImages {
  images: (ChatViewedImage)[];
}
export interface ChatViewedImage {
  path: string;
  pending: boolean;
  width?: number | null;
  height?: number | null;
}
export interface ChatFold {
  fold: string;
  label: string;
  open: boolean;
  agents: number;
}
/** A provider that has not answered yet. */
export interface ChatStarting { label: string; provider?: Provider | null }
/** An account and its model, as one side of a handoff. */
export interface ChatModel { provider?: Provider | null; name: string; hint: string }
export interface ChatNamed { label: string; detail: string | null; path: string | null; provider: "claude" | "codex" | "antigravity" | null }
export interface ChatHandoff { from: ChatModel[]; to: ChatModel }

export interface ChatMarker {
  icon: ChatIcon;
  label: string;
  detail?: string | null;
  handoff?: ChatHandoff | null;
  failed: boolean;
  chat?: ChatLink | null;
  action?: string | null;
  named: boolean;
  card: boolean;
  retryRun?: string | null;
}
export interface ChatAgents {
  agents: (ChatAgent)[];
  group?: string | null;
  hidden: number;
  open: boolean;
}
export type ChatAgentState = "queued" | "running" | "waiting" | "idle" | "completed" | "failed" | "stopped";
export interface ChatAgent {
  id: string;
  title: string;
  provider?: Provider | null;
  state: ChatAgentState;
  needs?: string | null;
  detail?: string | null;
  event?: string | null;
  startedAt?: number | null;
  endedAt?: number | null;
  thread?: string | null;
  server?: string | null;
}
export interface ChatPlan {
  id: string;
  title: string;
  text: string;
  streaming: boolean;
  foldable: boolean;
}
export interface ChatPagePicture {
  attachment: string;
  width: number;
  height: number;
}
export interface ChatPage {
  attachment: string;
  title: string;
  pictures: ChatPagePicture[];
}
export interface ChatApp {
  server: string;
  tool: string;
}
export type ChatSetupPhase = "running" | "done" | "failed" | "cancelled";
export type ChatStageStatus = "pending" | "running" | "done" | "skipped" | "warning" | "failed";
export interface ChatSetupStage {
  label: string;
  status: ChatStageStatus;
  detail?: string | null;
  percent?: number | null;
  startedAt?: number | null;
  endedAt?: number | null;
  output: (string)[];
}
export interface ChatSetup {
  phase: ChatSetupPhase;
  embedded: boolean;
  checking: boolean;
  canGoLocal: boolean;
  scriptStarted: boolean;
  scriptFailed: boolean;
  stages: (ChatSetupStage)[];
  error?: string | null;
  branch?: string | null;
  base?: string | null;
  path?: string | null;
  script?: string | null;
  terminal?: string | null;
  startedAt?: number | null;
  endedAt?: number | null;
}
export type ChatTurn = "working" | "needsApproval" | "needsInput" | "done" | "failed" | "stopped";
export type ChatDetail = { kind: "loading" } | { kind: "missing"; data: ChatMissing } | { kind: "command"; data: ChatCommand } | { kind: "edit"; data: ChatEdit } | { kind: "read"; data: ChatRead } | { kind: "search"; data: ChatSearch } | { kind: "web"; data: ChatWeb } | { kind: "todo"; data: ChatTodo } | { kind: "tool"; data: ChatTool } | { kind: "question"; data: ChatQuestions } | { kind: "thought"; data: ChatText } | { kind: "text"; data: ChatText };
export interface ChatMissing {
  message: string;
  failed: boolean;
}
export interface ChatText {
  text: string;
}
export interface ChatRun {
  text: string;
  color?: string | null;
  background?: string | null;
  bold: boolean;
  dim: boolean;
  italic: boolean;
  underline: boolean;
  strike: boolean;
}
export interface ChatOutputText {
  runs: (ChatRun)[];
  plain: string;
  cut: boolean;
}
export interface ChatCommand {
  item: string;
  thread?: string | null;
  command: string;
  output: ChatOutputText;
  exitCode?: number | null;
  running: boolean;
  loading: boolean;
  missing?: ChatMissing | null;
}
export interface ChatEdited {
  path: string;
  from?: string | null;
  operation: string;
}
export interface ChatEdit {
  item: string;
  files: (ChatEdited)[];
  additions?: number | null;
  deletions?: number | null;
  patch?: string | null;
  rows: number;
  cut: boolean;
  failure?: string | null;
}
export interface ChatRead {
  path: string;
  from?: number | null;
  to?: number | null;
  code: string;
  note?: string | null;
}
export interface ChatFoundLine {
  line?: number | null;
  text: string;
}
export interface ChatFound {
  path: string;
  lines: (ChatFoundLine)[];
}
export interface ChatSearch {
  pattern?: string | null;
  looked?: string | null;
  files: (ChatFound)[];
  more: number;
  failure?: string | null;
}
export interface ChatWebResult {
  title: string;
  url?: string | null;
  snippet?: string | null;
}
export interface ChatWeb {
  queries: (string)[];
  results: (ChatWebResult)[];
}
export type ChatStepState = "open" | "running" | "done";
export interface ChatStep {
  text: string;
  state: ChatStepState;
}
export interface ChatTodo {
  steps: (ChatStep)[];
}
export interface ChatField {
  name: string;
  value: string;
  json: boolean;
}
export interface ChatTool {
  item: string;
  input: (ChatField)[];
  output?: string | null;
  json: boolean;
  image?: string | null;
  images: number;
  cut: boolean;
  loading: boolean;
  missing?: ChatMissing | null;
}
export interface ChatQuestion {
  question: string;
  options: (string)[];
  answer?: string | null;
  files: ChatFile[];
}
export interface ChatQuestions {
  questions: (ChatQuestion)[];
}
export type ChatClock = "system" | "12-hour" | "24-hour";
export type ChatToolCalls = "showAll" | "hideSuccessful" | "hideAll" | "zen";
export type ChatFoldKind = "turn" | "attempt" | "group" | "line";
export type ChatOriginKind = "subagent" | "side" | "workflow";
export interface ChatOrigin {
  kind: ChatOriginKind;
  id: string;
  server?: string | null;
  title?: string | null;
}
export interface ChatState {
  loaded: boolean;
  live: boolean;
  clockAhead: number;
  deleted: boolean;
  error?: string | null;
  hasEarlier: boolean;
  loadingEarlier: boolean;
  earlierError?: string | null;
  working: boolean;
  runningRun?: string | null;
  starting?: ChatStarting | null;
  turn?: ChatTurn | null;
  turnOf?: string | null;
  problem?: string | null;
  missing?: ChatMissingFolder | null;
  origin?: ChatOrigin | null;
  sent?: string | null;
  lastSaid?: string | null;
  names: number;
  queued: number;
  needs?: ChatNeeds | null;
  stop?: ChatStop | null;
  waiting?: ChatWaiting | null;
  yours?: ChatWaiting | null;
  rest?: ChatRest | null;
}
export type ChatAssetKind = "attachment" | "file" | "output";
export interface ChatAddress {
  url: string;
  expiresAt: number;
}
export interface ChatLiveOutput {
  output: ChatOutputText;
  started: boolean;
  error?: string | null;
}
export interface ChatLinked { server: string | null; thread: string }
export interface ChatFileLink {
  path: string;
  line?: number | null;
  endLine?: number | null;
  column?: number | null;
}
export interface ChatLinksModule {
  fileLink(url: string): ChatFileLink | null;
}
export type ChatPromptContextKind = "picture" | "attachment" | "terminal" | "element" | "annotation" | "review" | "excerpt" | "pullRequest" | "mention" | "skill" | "thread" | "environment" | "response" | "other";
export interface ChatPointedPart { name: string; place?: string | null; html?: string | null; styles?: string | null }
export interface ChatPointed { address?: string | null; parts: ChatPointedPart[]; changes: number }
export type ChatPullState = "open" | "draft" | "merged" | "closed";
export interface ChatPull { number: number; state: ChatPullState; url: string; head: string; base: string }
export interface ChatPromptContext {
  id: string;
  kind: ChatPromptContextKind;
  label: string;
  title: string;
  note?: string | null;
  text?: string | null;
  code?: string | null;
  language?: string | null;
  line?: number | null;
  page?: ChatPointed | null;
  pull?: ChatPull | null;
  target?: string | null;
  server?: string | null;
  loose: boolean;
  quote?: ChatQuote | null;
}
export interface ChatQuote { server: string | null; thread: string; message: string; text: string; before: string; after: string; comment: string | null }
export interface ChatCopied { text: string; html: string }
export interface ChatCitation { version: number; environmentId: string; threadId: string; messageId: string; text: string; start: number; end: number; prefix: string; suffix: string }
export interface ChatReported { threadId: string; environmentId?: string | null; title: string }
export interface ChatReply { id: string; label: string; itemId: string; citation: ChatCitation; subagents: (ChatReported)[] }
export interface ChatMark {
  key: string;
  text: string;
  answer?: string | null;
}
export interface ChatLone {
  parent?: string | null;
  provider?: Provider | null;
  model: string;
  effort?: string | null;
  hasWork: boolean;
  state: ChatAgentState;
  needs?: string | null;
  startedAt?: number | null;
  endedAt?: number | null;
}
export interface ChatChildStep { label: string; calls?: string | null; text?: string | null }
export interface ChatChild { id: string; role: string; prompt: string; cut: boolean; steps?: ChatChildStep[] | null }
export interface ChatMissingFolder { path: string; ofProject: boolean; canMove: boolean; canLeave: boolean }
export interface ChatHit {
  total: number;
  index: number;
  item?: string | null;
  occurrence: number;
}
export interface ChatOther {
  thread: string;
  title: string;
  question: boolean;
}
export interface ChatNeeds {
  title: string;
  agents: boolean;
  chats: ChatOther[];
}
export interface ChatStop {
  run: string;
  since: number;
  unresponsive: boolean;
  canForce: boolean;
}
export interface ChatTask {
  id: string;
  kind: "subagent" | "command" | "monitor" | "task" | "pullRequest";
  title: string;
  awaited: boolean;
  activity?: string | null;
  startedAt?: number | null;
  thread?: string | null;
  needs?: string | null;
  command?: ChatCommand | null;
  link?: string | null;
  agent?: ChatAgent | null;
  pull?: ChatWatched | null;
}
export interface ChatWatched { number: number; repository: string; title: string; state: ChatPullState; head: string; base: string; author?: string | null; additions?: number | null; deletions?: number | null; checks?: string | null; conflict: boolean; review?: string | null }
export interface ChatWaiting {
  title: string;
  detail?: string | null;
  yours: boolean;
  commands: boolean;
  startedAt?: number | null;
  tasks: ChatTask[];
}
export interface ChatRest {
  kind: "snoozed" | "settled" | "woke";
  at?: number | null;
}

// --- stand-ins: enough of the timeline to look at the screen, not its rules ---
type Json = Record<string, any>;
type Listen<T> = (value: T) => void;

const plainText = (text: string) => text.replace(/\u001b\[[0-9;]*m/g, "");
const colors: Record<string, string> = { "31": "#f87171", "32": "#4ade80", "33": "#facc15", "34": "#60a5fa" };
function outputOf(text: string): ChatOutputText {
  const runs: ChatRun[] = [];
  let color: string | null = null;
  let bold = false;
  for (const part of text.split(/(\u001b\[[0-9;]*m)/)) {
    const code = /^\u001b\[([0-9;]*)m$/.exec(part)?.[1];
    if (code !== undefined) {
      if (code === "0" || code === "") [color, bold] = [null, false];
      else if (code === "1") bold = true;
      else color = colors[code] ?? null;
    } else if (part) runs.push({ text: part, color, bold, dim: false, italic: false, underline: false, strike: false });
  }
  return { runs, plain: plainText(text), cut: false };
}

const time = (iso: string): ChatTime => ({ short: iso.slice(11, 16), full: `Dec 23, 2026, ${iso.slice(11, 19)}` });
const base = (item: Json, label: string, icon: ChatIcon, detail: ChatDetail | null, failed = false): ChatLine => ({
  id: item.id, label, icon, look: failed ? "failedCall" : "quiet", answer: null, time: time(item.startedAt), expandable: detail !== null, open: false, detail, link: null, chats: [],
});

function lineOf(item: Json): ChatLine | null {
  const failed = item.status === "failed";
  switch (item.type) {
    case "reasoning":
      return base(item, item.text.split("\n")[0], "brain", { kind: "thought", data: { text: item.text } });
    case "command_execution":
      return base(item, `${item.status === "running" ? "Running" : "Ran"} ${item.input}`, "terminal", { kind: "command", data: { item: item.id, command: item.input, output: outputOf(item.output ?? ""), exitCode: item.exitCode ?? null, running: item.status === "running", loading: false } }, failed);
    case "file_change": {
      const patch = item.diffStr ? `--- a/${item.fileName}\n+++ b/${item.fileName}\n${item.diffStr}` : null;
      return base(item, `Edited ${item.fileName} +${item.additions} -${item.deletions}`, "square-pen", { kind: "edit", data: { item: item.id, files: [{ path: item.fileName, from: null, operation: "update" }], additions: item.additions, deletions: item.deletions, patch, rows: item.diffStr ? item.diffStr.trimEnd().split("\n").length : 0, cut: false, failure: null } });
    }
    case "file_search":
      return base(item, `Searched for ${item.pattern}`, "search", { kind: "search", data: { looked: item.pattern, more: 0, files: item.results.map((hit: Json) => ({ path: hit.fileName, lines: [{ line: hit.line, text: hit.preview }] })) } });
    case "web_search":
      return base(item, `Searched the web for ${item.patterns[0]}`, "globe", { kind: "web", data: { queries: item.patterns, results: item.results.map((hit: Json) => ({ ...hit, snippet: "A stage 1 proposal for the language." })) } });
    case "todo_list": {
      const states: Record<string, ChatStepState> = { completed: "done", running: "running", pending: "open" };
      return base(item, "Updated the to-do list", "list-todo", { kind: "todo", data: { steps: item.steps.map((step: Json) => ({ text: step.text, state: states[step.status] })) } });
    }
    case "dynamic_tool":
      return base(item, item.toolName, "wrench", { kind: "tool", data: { item: item.id, input: Object.entries(item.input).map(([name, value]) => ({ name, value: typeof value === "object" ? JSON.stringify(value, null, 2) : String(value), json: typeof value === "object" && value !== null })), output: JSON.stringify(item.output, null, 2), json: true, image: null, images: 0, cut: false, loading: false } }, failed);
    default:
      return null;
  }
}

const duration = (ms: number) => (ms < 60_000 ? `${(ms / 1000).toFixed(1)}s` : `${Math.floor(ms / 60_000)}m ${Math.round((ms % 60_000) / 1000)}s`);

export class ChatFeed {
  private items: Json[] = [];
  private runs: Json[] = [];
  /** The first turn that is loaded. */
  private from = 0;
  private opened = new Set<string>();
  private rows = new Map<string, ChatRow>();
  private order: string[] = [];
  private changes = new Set<Listen<ListChange>>();
  private states = new Set<Listen<ChatState>>();
  private setupRow: ChatSetup | null = null;
  private now: ChatState = { loaded: true, live: true, clockAhead: 0, deleted: false, error: null, hasEarlier: false, loadingEarlier: false, earlierError: null, working: false, runningRun: null, turn: null, problem: null, origin: null, sent: null, lastSaid: null, names: 0, queued: 0, waiting: null };

  constructor(_server: string, _thread: string) {}
  static sample(json: string): ChatFeed {
    const feed = new ChatFeed("", "");
    const chat = JSON.parse(json);
    feed.items = chat.turnItems;
    feed.runs = chat.runs;
    if (feed.runs.length > 500) feed.from = feed.runs.length - 300;
    feed.now = { ...feed.now, hasEarlier: feed.from > 0 };
    feed.build();
    return feed;
  }

  private build() {
    const rows: ChatRow[] = [];
    const add = (key: string, gap: number, body: ChatRowBody) => rows.push({ key, gap, body });
    const byRun = new Map<string, Json[]>();
    for (const item of this.items) byRun.get(item.runId)?.push(item) ?? byRun.set(item.runId, [item]);
    for (const run of this.runs.slice(this.from)) {
      const items = byRun.get(run.id)!;
      const user = items[0]!;
      const running = run.status === "running";
      const failed = run.status === "failed";
      add(user.id, 16, { kind: "user", data: { id: user.id, author: "you", sender: null, text: user.text, summary: user.text.split("\n")[0], files: [], contexts: [], time: time(user.startedAt), delivery: null, rewindTo: run.ordinal - 1, modelSwitch: null, fresh: false, groupedWithNext: false, groupedWithPrevious: false } });
      const rest = items.slice(1);
      const last = rest.at(-1);
      const final = !running && last?.type === "assistant_message" ? last : null;
      const before = final ? rest.slice(0, -1) : rest;
      const fold = `fold-${run.id}`;
      if (!running && before.length > 0) add(fold, 6, { kind: "turnFold", data: { fold: run.id, label: `Worked for ${duration(Date.parse(run.completedAt) - Date.parse(run.startedAt))}`, open: this.opened.has(run.id), agents: 0 } });
      if (running || this.opened.has(run.id)) {
        let tools: ChatLine[] = [];
        const flush = () => {
          if (tools.length === 0) return;
          const group = `group-${tools[0]!.id}`;
          const lines = tools.map((line) => ({ ...line, open: this.opened.has(line.id) }));
          const grouped = lines.length > 2;
          const open = this.opened.has(group);
          if (grouped) add(group, 0, { kind: "group", data: { group, label: `${lines.at(-1)!.label} · ${lines.length} steps`, icon: lines.at(-1)!.icon, time: lines.at(-1)!.time!, failed: false, open } });
          if (!grouped || open) add(`work-${tools[0]!.id}`, 0, { kind: "work", data: { lines, grouped, thoughts: false, thinking: false } });
          tools = [];
        };
        for (const item of before) {
          const line = lineOf(item);
          if (line) {
            tools.push(line);
            continue;
          }
          flush();
          if (item.type === "assistant_message") add(item.id, 8, { kind: "answer", data: { id: item.id, text: item.text, streaming: item.streaming, empty: false, sizes: [], meta: null } });
        }
        flush();
      }
      if (final) add(final.id, 16, { kind: "answer", data: { id: final.id, text: final.text, streaming: false, empty: false, sizes: [], meta: { id: final.id, badge: null, time: time(final.completedAt), canCopy: true, forkRun: run.id, canReply: true } } });
      if (failed) add(`failure-${run.id}`, 8, { kind: "failure", data: { label: "The agent stopped", message: "The connection to the model was lost.", limit: false, time: time(run.completedAt), verifyUrl: null, retryRun: run.id } });
      if (running) add(`working-${run.id}`, 6, { kind: "working", data: { startedAt: Date.now() - 74_000, compacting: false, preparing: false, agents: null, group: null, open: false } });
      if (user.text === EVENTS) for (const row of events()) rows.push(row);
    }
    if (this.setupRow) add("setup", 8, { kind: "setup", data: this.setupRow });
    const keys = rows.map((row) => row.key);
    const old = this.order;
    let head = 0;
    while (head < old.length && head < keys.length && old[head] === keys[head]) head += 1;
    let tail = 0;
    while (tail < old.length - head && tail < keys.length - head && old[old.length - 1 - tail] === keys[keys.length - 1 - tail]) tail += 1;
    const changed = rows.filter((row) => this.rows.has(row.key) && JSON.stringify(this.rows.get(row.key)) !== JSON.stringify(row)).map((row) => row.key);
    this.rows = new Map(rows.map((row) => [row.key, row]));
    this.order = keys;
    const same = head === keys.length && head === old.length;
    const splices = same ? [] : [{ at: head, removed: old.length - head - tail, keys: keys.slice(head, keys.length - tail) }];
    if (splices.length > 0 || changed.length > 0) for (const listener of this.changes) listener({ splices, changed });
    const run = this.runs.at(-1);
    const next: ChatState = { ...this.now, working: run?.status === "running", runningRun: run?.status === "running" ? run.id : null };
    this.say(next);
  }
  private say(next: ChatState) {
    this.now = next;
    for (const listener of this.states) listener(next);
  }

  keys() { return this.order; }
  row(key: string) { return this.rows.get(key) ?? null; }
  onChange(listener: Listen<ListChange>) { this.changes.add(listener); return () => void this.changes.delete(listener); }
  state() { return this.now; }
  onState(listener: Listen<ChatState>) { this.states.add(listener); return () => void this.states.delete(listener); }
  configure(_clock: ChatClock, _calls: ChatToolCalls) {}
  toggle(_kind: ChatFoldKind, id: string) {
    if (!this.opened.delete(id)) this.opened.add(id);
    this.build();
  }
  reveal(item: string) {
    const run = this.items.find((held) => held.id === item)?.runId;
    if (this.runs.findIndex((one) => one.id === run) < this.from) return null;
    if (!this.rows.has(item) && run) this.toggle("turn", run);
    return this.rows.has(item) ? item : null;
  }
  async fetch(_line: string) {}
  loadEarlier() {
    if (this.from === 0 || this.now.loadingEarlier) return;
    this.say({ ...this.now, loadingEarlier: true });
    setTimeout(() => {
      this.from = Math.max(0, this.from - 200);
      this.now = { ...this.now, hasEarlier: this.from > 0, loadingEarlier: false };
      this.build();
    }, 50);
  }
  loadBackTo(_item: string | null) {
    this.from = Math.min(this.from, 200);
    this.loadEarlier();
  }
  reload() {}
  async asset(_kind: ChatAssetKind, at: string, _index: number | null): Promise<ChatAddress> {
    if (at.includes("missing")) throw new Error("The file does not exist.");
    return { url: `data:image/png;base64,${PICTURE}`, expiresAt: Date.now() + 3_600_000 };
  }
  async saveAsset(_kind: ChatAssetKind, _at: string, _index: number | null, _to: string) {}
  async picture(_kind: ChatAssetKind, _at: string, _index: number | null): Promise<string> { return "data:image/png;base64,"; }
  static async saveBytes(_bytes: Uint8Array, _to: string) {}
  static pictureOf(_bytes: Uint8Array): string { return "data:image/png;base64,"; }
  async attachBytes(_bytes: Uint8Array, _name: string) {}
  async attach(_kind: ChatAssetKind, _at: string, _index: number | null, _name: string) {}
  async findsFolder(_path: string): Promise<boolean> { return false; }
  async changeFolder(_path: string | null, _ofProject: boolean): Promise<void> { this.say({ ...this.now, missing: null }); }
  async forceStop(_run: string): Promise<string | null> { this.say({ ...this.now, stop: null }); return "The agent is still shutting down."; }
  async resume() { this.say({ ...this.now, rest: null }); }
  async stop() { this.say({ ...this.now, waiting: null }); }
  async cancelSetup(): Promise<boolean> { if (this.setupRow) this.setupRow = { ...this.setupRow, phase: "cancelled" }; this.build(); return true; }
  text(item: string) { return this.items.find((held) => held.id === item)?.text ?? null; }
  marks(): ChatMark[] {
    return this.runs.slice(this.from).map((run) => {
      const items = this.items.filter((item) => item.runId === run.id);
      return { key: items[0]!.id, text: items[0]!.text, answer: items.filter((item) => item.type === "assistant_message").at(-1)?.text.replace(/[#*`>|]/g, "").slice(0, 300) ?? null };
    });
  }
  async find(query: string, item: string | null, occurrence: number, step: number, row: string | null): Promise<ChatHit> {
    const hits = this.items.flatMap((held) => {
      const text = held.type === "user_message" || held.type === "assistant_message" ? held.text.replace(/[*`]/g, "").toLowerCase() : "";
      return Array.from({ length: text.split(query.toLowerCase()).length - 1 }, (_, at) => ({ item: held.id as string, occurrence: at }));
    });
    if (hits.length === 0) return { total: 0, index: 0, item: null, occurrence: 0 };
    const at = hits.findIndex((hit) => hit.item === item && hit.occurrence === occurrence);
    const below = item || !row ? -1 : this.items.findIndex((held) => held.id === row);
    const next = below < 0 ? -1 : hits.findIndex((hit) => this.items.findIndex((held) => held.id === hit.item) >= below);
    const index = at >= 0 ? (at + step + hits.length) % hits.length : next >= 0 ? next : hits.length - 1;
    return { total: hits.length, index, ...hits[index]! };
  }
  async workLocally(): Promise<string | null> { return "queue"; }
  async retry(_run: string) { throw new Error("The server is not connected."); }
  async saveText(_item: string, to: string, _inFolder: boolean): Promise<string> { return to; }
  rewindsFiles(_turn: number): ChatRewindFiles | null { return "files"; }
  handoffTo(_instance: string, _model: string): ChatHandoff | null { return null; }
  marked(text: string): string | null {
    const hidden = (part: string) => part.replace(/[ -/:-@[-`{-~]/g, (c) => String.fromCharCode(0xe100 + c.charCodeAt(0)));
    const chip = (...parts: string[]) => `\uE000${parts.map(hidden).join("\uE001")}\uE002`;
    const marked = text.replace(/\[([^\]]+)\]\(([^)\s]+)\)/g, (all, label: string, target: string) => {
      const context = /^vanish-context:\/\/v1\/([^/]+)\//.exec(target);
      if (context) return chip(context[1]!, label, target, all);
      const [path, line] = target.split(":");
      if (/^https?:/.test(target) || !path!.endsWith(label)) return all;
      return chip("file", path!.split("/").at(-1)! + (line ? ` · L${line}` : ""), target, all);
    });
    return marked === text ? null : marked;
  }
  quote(_address: string): ChatQuote | null { return null; }
  /** Null: copied as it is shown. */
  copied(_text: string, _selected: string, _near: number | null, _math: boolean): ChatCopied | null { return null; }
  cite(message: string, _text: string, selected: string, _near: number | null): string | null {
    return `[Assistant quote](vanish-citation://v1/stub/queue/${encodeURIComponent(message)}?${["text=" + encodeURIComponent(selected), "start=0", "end=" + selected.length, "prefix=", "suffix="].join("&")})`;
  }
  reply(message: string): ChatReply | null {
    const text = this.text(message)?.slice(0, 300);
    if (!text) return null;
    const citation = { version: 1, environmentId: "stub", threadId: "queue", messageId: message, text, start: 0, end: text.length, prefix: "", suffix: "" };
    return { id: `response_${message.replace(/[^a-z0-9_-]+/gi, "-")}`, label: text.replace(/\s+/g, " ").slice(0, 64), itemId: message, citation, subagents: [] };
  }
  linkedChat(_address: string): ChatLinked | null { return null; }
  async signIn(_name: string, _place: string): Promise<string | null> { return "https://example.com/approve"; }
  async finishSignIn(_name: string, _place: string, _address: string) {}
  withoutSignIn(_name: string): ChatWithoutSignIn { return "turnOff"; }
  async skipSignIn(_name: string) {}
  turnOf(_path: string): number | null { return null; }
  skill(_name: string): ChatNamed | null { return null; }
  model(_mention: string): ChatNamed | null { return null; }
  async rewind(_message: string, _turn: number, _files: boolean): Promise<ChatTakenBack> { throw new Error("Not connected to a server."); }
  async fork(_run: string | null, _aside: boolean, _from: string | null) { return "queue"; }
  append(item: string, text: string) {
    const held = this.items.find((one) => one.id === item);
    if (held) held.text += text;
    this.build();
  }
  upsert(json: string) {
    const given = JSON.parse(json);
    const item = given.item ?? given;
    const at = this.items.findIndex((one) => one.id === item.id);
    if (at < 0) this.items.push(item);
    else this.items[at] = item;
    this.build();
  }
  setup(json: string) { this.setupRow = JSON.parse(json); this.build(); }
  dispose() { this.changes.clear(); this.states.clear(); }
}

export class ChatOutput {
  constructor(_server: string, _thread: string, _item: string) {}
  now(): ChatLiveOutput { return { output: { runs: [], plain: "", cut: false }, started: false, error: null }; }
  onChange(_listener: Listen<ChatLiveOutput>) { return () => {}; }
  dispose() {}
}

/** A subagent that takes no messages: two of the fixture's agents. */
export class ChatAlone {
  static async close(_server: string, _thread: string): Promise<void> {}
  static async work(_server: string, _thread: string): Promise<ChatChild[]> { return []; }
  constructor(_server: string, private thread: string) {}
  now(): ChatLone | null {
    const started = Date.now() - 900_000;
    if (this.thread === "agent-review") return { parent: "queue", provider: "claude", model: "Opus 5.6", effort: "High", hasWork: false, state: "completed", needs: null, startedAt: started, endedAt: started + 180_000 };
    if (this.thread === "agent-reader") return { parent: "queue", provider: "claude", model: "Haiku 5.5", hasWork: true, state: "running", needs: null, startedAt: Date.now() - 240_000, endedAt: null };
    return null;
  }
  onChange(_listener: Listen<ChatLone | null>) { return () => {}; }
  dispose() {}
}

export type ChatRewindFiles = "files" | "repositories";
export interface PullRequestName { host: string; repository: string; number: number }
export interface ChatPullLink { watched: boolean; now?: ChatWatched | null }
export interface ChatPullsModule {
  address(server: string, thread: string, text: string): string | null;
  linked(server: string, thread: string, address: string): ChatPullLink | null;
  name(address: string): PullRequestName | null;
  commit(server: string, thread: string, address: string): Promise<string | null>;
  link(server: string, thread: string, address: string): Promise<void>;
  unlink(server: string, thread: string, pull: PullRequestName): Promise<void>;
  watch(server: string, thread: string, pull: PullRequestName, watching: boolean): Promise<void>;
}
const pull = /^https:\/\/([^/]+)\/([^/]+\/[^/]+)\/pull\/(\d+)/;
export const ChatPulls: ChatPullsModule = {
  address: (_server, _thread, text) => pull.exec(text)?.[0] ?? null,
  linked: () => null,
  name(address) {
    const found = pull.exec(address);
    return found ? { host: found[1]!, repository: found[2]!, number: Number(found[3]) } : null;
  },
  commit: async () => null,
  link: async () => {},
  unlink: async () => {},
  watch: async () => {},
};
export const ChatLinks: ChatLinksModule = {
  fileLink(url) {
    const found = /^([^:]+?)(?::(\d+))?$/.exec(url);
    return found ? { path: found[1]!, line: found[2] ? Number(found[2]) : null, endLine: null, column: null } : null;
  },
};

/** A small drawing of a window. */
const PICTURE = "iVBORw0KGgoAAAANSUhEUgAAAHgAAABLCAIAAAA06NSGAAAA3ElEQVR42u3bMRGAQAwEQGRQoOIrtKAEiSihwQQOKCjgc78zp2DJZy4FU2urfJAJAWjQAho0aAqgo6DneZEPAho0aAFdE/o8rz4DGjRo0KBBgwYNWo8GDVpAg5YX0Nt+BAR0rGkUtNXBdNQd3cm31DrUO9ACGjRoBOpdVB/PhDbR496NlaDtaHscdDfvQ70DDVpAgwaNQI+OunFyoE20W7wCtB3tFgfd5ftQ70CDFtCgQSNQ76JunNrQJtot7gT/6VsOCm2ih/zPUECDFtCgQYt6V+5urAdtopk+Qd+qRRBfElHx/QAAAABJRU5ErkJggg==";

/** The first message of the sample that shows every kind of row. */
const EVENTS = "Show every kind of event.";
const at: ChatTime = { short: "09:41", full: "Dec 23, 2026, 09:41:12" };
const marker = (icon: ChatIcon, label: string, rest: Partial<ChatMarker> = {}): ChatRowBody => ({ kind: "marker", data: { icon, label, detail: null, failed: false, chat: null, action: null, named: false, card: false, retryRun: null, ...rest } });
const prompt = (id: string, text: string, rest: Partial<ChatPrompt> = {}): ChatRowBody => ({ kind: "user", data: { id, author: "you", sender: null, text, summary: text.split("\n")[0]!, files: [], contexts: [], time: at, delivery: null, rewindTo: null, modelSwitch: null, fresh: false, groupedWithNext: false, groupedWithPrevious: false, ...rest } });
const agent = (id: string, title: string, rest: Partial<ChatAgent>): ChatAgent => ({ id, title, provider: "claude", state: "running", needs: null, detail: null, startedAt: Date.now() - 65_000, endedAt: null, thread: id, ...rest });

function events(): ChatRow[] {
  const long = Array.from({ length: 30 }, (_, line) => `Line ${line + 1} of a long message that somebody pasted from a log file.`).join("\n");
  const bodies: ChatRowBody[] = [
    { kind: "page", data: { attachment: "page", title: "Load of the last night", pictures: [{ attachment: "page-wide", width: 736, height: 220 }, { attachment: "page-narrow", width: 360, height: 300 }] } },
    prompt("p-long", long),
    prompt("p-files", "Look at these.", { files: [{ id: "f1", name: "screenshot.png", mime: "image/png", kind: "image", size: "PNG · 1.2 MB" }, { id: "f2", name: "error-report-of-last-night.pdf", mime: "application/pdf", kind: "file", size: "PDF · 340 KB" }], modelSwitch: "Switched to Claude Opus 5.5" }),
    prompt("p-contexts", "Why does [Terminal 1 lines 3 to 5](vanish-context://v1/terminal/c1) fail since [queue.rs](vanish-context://v1/mention/c2)? See [Seed the database](vanish-context://v1/thread/c4) and [an old excerpt](vanish-context://v1/terminal/gone).", {
      contexts: [
        { id: "c1", kind: "terminal", label: "Terminal 1 lines 3 to 5", title: "Terminal 1", note: "Lines 3–5", code: "error[E0308]: mismatched types\n  --> src/queue.rs:41:9\n   | expected `usize`, found `u32`", loose: false },
        { id: "c2", kind: "mention", label: "queue.rs", title: "src/queue.rs", target: "src/queue.rs", loose: false },
        { id: "c3", kind: "review", label: "worker.rs L12 to L15", title: "src/worker.rs", note: "Unstaged · L12 to L15", text: "Drop this **whole** branch.", code: "@@ -12,2 +12,1 @@\n-    drain_all();\n     next();", language: "diff", target: "src/worker.rs", loose: true },
        { id: "c4", kind: "thread", label: "Seed the database", title: "Seed the database with sample orchards", target: "t-6", loose: false },
      ],
    }),
    { kind: "agents", data: { group: "failed", hidden: 0, open: true, agents: [agent("a5", "Update the docs", { state: "failed", detail: "The page does not exist." })] } },
    prompt("p-steer", "Stop at the first failure.", { delivery: { steer: true, note: "waiting to be read", failed: false, hint: "The agent reads it at its next step." } }),
    prompt("p-failed", "And now the other one.", { delivery: { steer: false, note: "Not sent", failed: true, hint: "The server did not answer." } }),
    prompt("p-agent", "The migration is ready.\n\nI changed **three** files and ran the tests.", { author: "agent", sender: { thread: "flaky", title: "Migrate the store" }, summary: "The migration is ready." }),
    { kind: "live", data: { group: "g1", label: "Running bun test", spoken: "Running bun test", icon: "terminal", failed: false, active: true, open: false, thought: "The test waits for a port that the last run still holds." } },
    { kind: "thinking", data: { label: null, group: null, open: false } },
    { kind: "work", data: { grouped: false, thoughts: false, thinking: false, lines: [
      { ...base({ id: "w1", startedAt: "2026-12-23T09:41:00Z" }, "Asked: Which database?", "message-circle", { kind: "question", data: { questions: [{ files: [], question: "Which database should the tests use?", options: ["SQLite", "Postgres"], answer: "SQLite" }] } }), answer: "SQLite" },
      { ...base({ id: "w2", startedAt: "2026-12-23T09:41:00Z" }, "Command approval declined", "x", null), look: "notice" },
      { ...base({ id: "w3", startedAt: "2026-12-23T09:41:00Z" }, "The model is busy, trying again in 20 s", "circle-alert", null), look: "warning" },
      { ...base({ id: "w4", startedAt: "2026-12-23T09:41:00Z" }, "Sent a message to", "message-square", null), chats: [{ thread: "flaky", title: "Fix the flaky upload test" }] },
      { ...base({ id: "w5", startedAt: "2026-12-23T09:41:00Z" }, "Read the old parser finished", "bot", null), agent: agent("w5", "Read the old parser", { state: "completed", detail: "Three callers use the old names", event: "Finished 09:41" }) },
    ] } },
    { kind: "agents", data: { group: "agents", hidden: 2, open: false, agents: [
      agent("a1", "Read the old parser", { detail: "Reading src/parser.rs" }),
      agent("a2", "Port the tests", { needs: "Needs approval" }),
      agent("a3", "Measure the start", { provider: "codex", state: "completed", detail: "412 ms before, 38 ms after", endedAt: Date.now() }),
    ] } },
    { kind: "images", data: { images: [{ path: "C:/work/harbor-api/shots/before.png", pending: false, width: 800, height: 600 }, { path: "C:/work/harbor-api/shots/after.png", pending: false, width: 800, height: 600 }] } },
    marker("minimize-2", "Context compacted", { detail: "182k → 24k tokens" }),
    marker("git-fork", "Forked from", { detail: "Refactor the event queue", chat: { thread: "queue", title: "Refactor the event queue" }, action: "Open source thread" }),
    marker("arrow-right-left", "Handed off to Codex", { detail: "gpt-5.5" }),
    marker("circle-stop", "Run interrupted", { detail: "Stopped to free the port.", chat: { thread: "docs", title: "Write the setup guide" }, action: "Open thread", named: true }),
    marker("message-square", "Created thread", { card: true, chat: { thread: "docs", title: "Write the setup guide" } }),
    { kind: "attemptFold", data: { fold: "attempt", label: "Worked for 12s", open: false, agents: 0 } },
    { kind: "failure", data: { label: "The workspace could not be prepared", message: "git worktree add failed: the branch is checked out elsewhere.", limit: false, time: at, verifyUrl: null, retryRun: "run-1" } },
    { kind: "plan", data: { id: "plan-1", title: "Move the queue into its own crate", text: "## Goal\n\nThe queue is used by two programs.\n\n1. Make the crate\n2. Move `queue.rs`\n3. Change both callers\n\n## Not part of this\n\n- The worker\n- The settings", streaming: false, foldable: false } },
    { kind: "setup", data: { phase: "running", embedded: false, checking: false, canGoLocal: true, scriptStarted: true, scriptFailed: true, error: null, branch: "vanish/queue-crate", base: "main", path: "C:/work/harbor-api-queue", script: "bun install", terminal: "setup", startedAt: Date.now() - 21_000, endedAt: null, stages: [
      { label: "Check project and base branch", status: "done", detail: null, percent: null, startedAt: 0, endedAt: 1200, output: [] },
      { label: "Fetch base branch", status: "skipped", detail: null, percent: null, startedAt: null, endedAt: null, output: [] },
      { label: "Check out files", status: "running", detail: null, percent: 62, startedAt: Date.now() - 8000, endedAt: null, output: [] },
      { label: "Install packages", status: "failed", detail: "exit 1", percent: null, startedAt: 0, endedAt: 9000, output: ["$ bun install", "error: package \"left\" not found", "error: install failed"] },
      { label: "Start agent", status: "pending", detail: null, percent: null, startedAt: null, endedAt: null, output: [] },
    ] } },
    { kind: "failure", data: { label: "Usage limit reached.", message: "Your plan resets at 14:00.", limit: true, time: at, verifyUrl: null, retryRun: null } },
  ];
  return bodies.map((body, index) => ({ key: `event-${index}`, gap: 12, body }));
}
