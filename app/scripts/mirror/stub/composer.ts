// The composer's part of the stand-in, in step with ext/vanish-native/src/composer: it has nothing
// to show, `fixture.ts` does.
import type { SidebarMark } from "./sidebar";
import type { Provider } from "./types";
import { chipSpansOf, lineOf, styledOf, type ChipSpan, type Styled } from "../../../src/features/composer/logic";

export class ComposerText {
  private revision = 0;
  private text = "";

  edit(revision: number, start: number, end: number, text: string) {
    if (revision !== this.revision + 1 || start > end || end > this.text.length) return false;
    this.revision = revision;
    this.text = this.text.slice(0, start) + text + this.text.slice(end);
    return true;
  }

  lineStart(line: number) {
    let start = 0;
    for (let row = 0; row < line; row++) {
      const end = this.text.indexOf("\n", start);
      if (end < 0) return this.text.length;
      start = end + 1;
    }
    return start;
  }

  wordStart(line: number, column: number) {
    const word = lineOf(this.text, line).slice(0, column);
    let at = word.length;
    while (at > 0 && !/\s/.test(word[at - 1]!)) at--;
    return at;
  }

  async read(revision: number, first: number, last: number, rich: boolean): Promise<{ revision: number; markdown: Styled[]; chips: ChipSpan[] } | null> {
    if (revision !== this.revision) return null;
    return { revision, markdown: rich ? styledOf(this.text, Math.max(first - 40, 0), last + 41) : [], chips: chipSpansOf(this.text) };
  }

  dispose() {}
}

type ComposerRuntimeMode = "approval-required" | "auto-accept-edits" | "auto" | "full-access";

interface ComposerModeLimit {
  mode: ComposerRuntimeMode;
  why: string;
}

interface ComposerPastedKey {
  name: string;
  value: string;
}

type ComposerInteractionMode = "default" | "plan";

interface ComposerChat {
  server: string;
  thread: string;
}

interface ComposerStatus {
  agent?: { tone: "finished" | "working" | "waiting" | "failed" | "stopped" | "unknown"; title: string; detail: string; explanation: string; releaseAfterRun?: string | null } | null;
  connected: boolean;
  server: string;
  givenUp: boolean;
  reason?: string | null;
  blocked?: string | null;
  started: boolean;
}

interface ComposerChoice {
  selection?: ComposerModelSelection | null;
  runtimeMode: ComposerRuntimeMode;
  interactionMode: ComposerInteractionMode;
}

interface ComposerOptionValue {
  id: string;
  value: string;
}

interface ComposerModelSelection {
  instanceId: string;
  model: string;
  options: (ComposerOptionValue)[];
}

interface ComposerOptionChoice {
  id: string;
  label: string;
  description?: string | null;
}

type ComposerOptionType = "select" | "boolean";

type ComposerOptionRole = "reasoning";

interface ComposerModelOption {
  id: string;
  label: string;
  type: ComposerOptionType;
  role?: ComposerOptionRole | null;
  choices: (ComposerOptionChoice)[];
  defaultValue?: string | null;
}

interface ComposerModel {
  slug: string;
  name: string;
  isNew: boolean;
  isLegacy: boolean;
  options: (ComposerModelOption)[];
}

interface ComposerUsageWindow {
  id: string;
  label: string;
  usedPercent: number;
  resetsAt?: number | null;
}

interface ComposerProvider {
  instanceId: string;
  driver?: Provider | null;
  label: string;
  problem?: string | null;
  models: (ComposerModel)[];
  runtimeModes: (ComposerRuntimeMode)[];
  supportsPlan: boolean;
  limits: (ComposerUsageWindow)[];
}

interface ComposerContextUse {
  usedTokens: number;
  maxTokens?: number | null;
  tellsParts: boolean;
}

interface ComposerContextItem {
  name: string;
  tokens: number;
}

interface ComposerContextPart {
  name: string;
  tokens: number;
  items: (ComposerContextItem)[];
}

type ComposerTurnPhase = "idle" | "starting" | "running" | "stopping";

interface ComposerTurn {
  phase: ComposerTurnPhase;
  runId?: string | null;
  canSteer: boolean;
  stopTimedOut: boolean;
  canResume: boolean;
}

type ComposerAttachmentKind = "image" | "file";

type ComposerAttachmentState = "preparing" | "uploading" | "ready" | "failed";

interface ComposerAttachment {
  id: string;
  preparedId?: string | null;
  name: string;
  kind: ComposerAttachmentKind;
  sizeBytes: number;
  preview?: string | null;
  text: boolean;
  state: ComposerAttachmentState;
  progress?: number | null;
  problem?: string | null;
}

interface ComposerFileText {
  text: string;
  cut: boolean;
}

interface ComposerQueuedMessage {
  runId: string;
  text: string;
  attachments: (ComposerAttachment)[];
  from?: string | null;
  automation?: string | null;
  runtimeMode?: ComposerRuntimeMode | null;
  interactionMode?: ComposerInteractionMode | null;
  held?: string | null;
  saving: boolean;
}

interface ComposerGoal {
  title: string;
  objective: string;
  progress: string;
  active: boolean;
  canResume: boolean;
  canClear: boolean;
}

type ComposerGoalAction = "resume" | "clear";

type ComposerNoticeTone = "info" | "warning" | "error";

interface ComposerNoticeAction {
  id: string;
  label: string;
}

interface ComposerNotice {
  id: string;
  tone: ComposerNoticeTone;
  title: string;
  detail?: string | null;
  actions: (ComposerNoticeAction)[];
  dismissible: boolean;
}

type ComposerApprovalDecision = "accept" | "acceptForSession" | "acceptAlways" | "decline" | "cancel";

interface ComposerApprovalOption {
  decision: ComposerApprovalDecision;
  label: string;
  warning?: string | null;
}

interface ComposerTextMark {
  line: number;
  start: number;
  end: number;
  label: string;
}

interface ComposerApproval {
  title: string;
  appName?: string | null;
  text: string;
  language?: string | null;
  marks: (ComposerTextMark)[];
  patch?: string | null;
  reason?: string | null;
  whyAsked?: string | null;
  options: (ComposerApprovalOption)[];
  supportsFeedback: boolean;
}

interface ComposerQuestionChoice {
  label: string;
  description: string;
  value: string;
  preview?: string | null;
}

interface ComposerQuestion {
  id: string;
  header: string;
  question: string;
  options: (ComposerQuestionChoice)[];
  multiSelect: boolean;
  minSelections?: number | null;
  allowCustomAnswer: boolean;
  required?: boolean | null;
}

interface ComposerQuestionSet {
  questions: (ComposerQuestion)[];
  dismissible: boolean;
}

interface ComposerProposedPlan {
  title: string;
  markdown: string;
}

interface ComposerSecretField {
  name: string;
  label: string;
  placeholder?: string | null;
  secret: boolean;
  optional: boolean;
}

interface ComposerSecretAsk {
  label: string;
  reason: string;
  url?: string | null;
  fields: (ComposerSecretField)[];
  toFile: boolean;
}

interface ComposerHandoffProject {
  id: string;
  title: string;
  path: string;
}

interface ComposerHandoffAccount {
  projectId?: string | null;
  instanceId: string;
  label: string;
  model: string;
  suggested: boolean;
  problem?: string | null;
  selection: string;
}

export interface ComposerHandoffPlace {
  environmentId: string;
  label: string;
  problem?: string | null;
  projects: (ComposerHandoffProject)[];
  accounts: (ComposerHandoffAccount)[];
  addTo?: string | null;
}

export interface ComposerHandoffPreview {
  estimate: string;
  included: string;
  paths: string;
  omissions: string;
  revision: string;
}
export interface ComposerHandoffAsk {
  checking: boolean;
  places?: (ComposerHandoffPlace)[] | null;
  preview?: ComposerHandoffPreview | null;
  proposed?: string | null;
  problem?: string | null;
}

interface ComposerRequest {
  id: string;
  chat: ComposerChat;
  from?: string | null;
  problem?: string | null;
  approval?: ComposerApproval | null;
  question?: ComposerQuestionSet | null;
  plan?: ComposerProposedPlan | null;
  secret?: ComposerSecretAsk | null;
  handoff?: ComposerHandoffAsk | null;
}

type ComposerSuggestionMarker = "@" | "$" | "/";

type ComposerSuggestionKind = "file" | "folder" | "thread" | "model" | "skill" | "command" | "app";

type ComposerSuggestionAction = "model" | "side" | "fork" | "clear" | "secret" | "limits";

interface ComposerSuggestion {
  id: string;
  kind: ComposerSuggestionKind;
  label: string;
  detail?: string | null;
  badge?: string | null;
  insert: string;
  action?: ComposerSuggestionAction | null;
  disabled?: string | null;
}

type ComposerDelivery = "auto" | "queue" | "steer";

type ComposerWorkspaceMode = "local" | "worktree";

interface ComposerWorkspace {
  mode: ComposerWorkspaceMode;
  branch?: string | null;
  worktreePath?: string | null;
  startFromOrigin: boolean;
  repositories?: (string)[] | null;
  repositoriesBranch?: string | null;
}

interface ComposerGroup {
  id: string;
  name: string;
  icon?: SidebarMark | null;
}

export interface ComposerMessage {
  resume?: string | null;
  text: string;
  attachments: (string)[];
  selection?: ComposerModelSelection | null;
  runtimeMode: ComposerRuntimeMode;
  interactionMode: ComposerInteractionMode;
  delivery: ComposerDelivery;
  freshContext: boolean;
  compactFirst: boolean;
  wasAway: boolean;
  contexts: unknown;
  workspace?: ComposerWorkspace | null;
  group?: ComposerGroup | null;
}

interface ComposerRecovery {
  id: string;
  text: string;
  contexts: unknown;
  models: ComposerModelSelection[];
  restored: boolean;
  arrived: boolean;
  missingFiles: boolean;
  deferred: boolean;
  freshContext: boolean;
}

interface ComposerStashed {
  id: string;
  snippet: string;
  files: number;
  at: number;
}

interface ComposerMachine {
  server: string;
  label: string;
  connected: boolean;
  projectId?: string | null;
}

interface ComposerWindow {
  app: string;
  title: string;
  takenAt: string;
}

export interface ComposerFile {
  path?: string | null;
  name: string;
  bytes?: Uint8Array | null;
  window?: ComposerWindow | null;
}

const none = () => () => {};
const idle = async (): Promise<never> => {
  throw new Error("Not connected to a server.");
};

interface ComposerAnswerFiles {
  question: string;
  slot: string;
}

interface ComposerModes {
  runtimeMode: ComposerRuntimeMode;
  interactionMode: ComposerInteractionMode;
}

export interface ComposerQueuedEdit {
  text: string;
  contexts: unknown;
  selection?: ComposerModelSelection | null;
  modes?: ComposerModes | null;
}

export class ComposerFiles {
  constructor(_server: string, _thread: string, _slot: string) {}
  close: () => void = () => {};
  attachments: () => ComposerAttachment[] = () => [];
  onAttachments: (listener: () => void) => () => void = none;
  attach: (files: ComposerFile[], resize: boolean) => Promise<string> = idle;
  detach: (id: string) => void = () => {};
  retryAttachment: (id: string) => void = () => {};
  fileText: (id: string) => Promise<ComposerFileText> = idle;
  clear: () => void = () => {};
  moveToMessage: () => void = () => {};
}

interface ComposerPlace {
  server: string;
  thread?: string;
  project?: string;
}

export class Composer {
  constructor(_server: string, _thread: string | null, _project: string | null) {}
  static chatLink = (thread: string, title: string) => `[${title}](vanish-context://v1/thread/thread_${thread})`;
  static handOver = async (_from: ComposerPlace, _to: ComposerPlace) => 0;
  static draftFileCount = async (_at: ComposerPlace) => 0;
  static recover = async (_at: ComposerPlace): Promise<ComposerRecovery | null> => null;
  static finishRecovery = (_at: ComposerPlace, _id: string, _unchanged: boolean) => false;
  static restored = async (_at: ComposerPlace, _id: string) => {};
  static onJournalError: (listener: (problem: string | null) => void) => () => void = none;
  static retryJournal = async () => {};
  static dropFiles = (_place: ComposerPlace) => {};
  close: () => void = () => {};
  status: () => ComposerStatus = () => ({ connected: false, server: "", givenUp: false, blocked: null, started: false });
  onStatus: (listener: () => void) => () => void = none;
  turn: () => ComposerTurn = () => ({ phase: "idle", runId: null, canSteer: false, stopTimedOut: false, canResume: false });
  onTurn: (listener: () => void) => () => void = none;
  requests: () => (ComposerRequest)[] = () => [];
  onRequests: (listener: () => void) => () => void = none;
  queue: () => (ComposerQueuedMessage)[] = () => [];
  onQueue: (listener: () => void) => () => void = none;
  goal: () => ComposerGoal | null = () => null;
  onGoal: (listener: () => void) => () => void = none;
  notices: () => (ComposerNotice)[] = () => [];
  onNotices: (listener: () => void) => () => void = none;
  context: () => ComposerContextUse | null = () => null;
  onContext: (listener: () => void) => () => void = none;
  compaction: () => number | null = () => null;
  onCompaction: (listener: () => void) => () => void = none;
  providers: () => (ComposerProvider)[] = () => [];
  onProviders: (listener: () => void) => () => void = none;
  favorites: () => (string)[] = () => [];
  onFavorites: (listener: () => void) => () => void = none;
  choice: () => ComposerChoice = () => ({ selection: null, runtimeMode: "full-access", interactionMode: "default" });
  onChoice: (listener: () => void) => () => void = none;
  switchable: () => (string)[] = () => [];
  onSwitchable: (listener: () => void) => () => void = none;
  machines: () => (ComposerMachine)[] = () => [];
  onMachines: (listener: () => void) => () => void = none;
  attachments: () => (ComposerAttachment)[] = () => [];
  onAttachments: (listener: () => void) => () => void = none;
  stashed: () => (ComposerStashed)[] = () => [];
  onStashed: (listener: () => void) => () => void = none;
  setFavorite: (model: string, on: boolean) => Promise<void> = idle;
  setSelection: (selection: ComposerModelSelection) => Promise<void> = idle;
  setRuntimeMode: (mode: ComposerRuntimeMode) => Promise<void> = idle;
  setInteractionMode: (mode: ComposerInteractionMode) => Promise<void> = idle;
  leastBusy: () => Promise<string | null> = async () => null;
  history: (before: number) => Promise<string | null> = async () => null;
  modeLimits: () => Promise<(ComposerModeLimit)[]> = async () => [];
  contextParts: () => Promise<(ComposerContextPart)[] | null> = async () => null;
  attach: (files: (ComposerFile)[], resize: boolean) => Promise<string> = idle;
  detach: (id: string) => void = () => {};
  retryAttachment: (id: string) => void = () => {};
  fileText: (id: string) => Promise<ComposerFileText> = idle;
  hasKey: (text: string) => boolean = () => false;
  onlyKey: (text: string) => ComposerPastedKey | null = () => null;
  pastedChat: (text: string) => string | null = () => null;
  skillText: (name: string) => Promise<string> = idle;
  secure: (text: string) => Promise<string> = idle;
  storeSecret: (name: string, value: string) => Promise<string> = idle;
  workIn: (worktree: string | null) => void = () => {};
  skills: () => string | null = () => null;
  onSkills: (listener: () => void) => () => void = none;
  suggest: (marker: ComposerSuggestionMarker, query: string, atStart: boolean, skills: boolean) => Promise<(ComposerSuggestion)[]> = idle;
  send: (id: string) => Promise<ComposerChat> = idle;
  stage: (message: ComposerMessage, models: ComposerModelSelection[], deferred: boolean) => Promise<string> = idle;
  startLike: (thread: string) => void = () => {};
  sendToModels: (id: string) => Promise<(string | null)[]> = idle;
  stop: () => Promise<void> = idle;
  resume: () => Promise<void> = idle;
  sendQueued: (runId: string) => Promise<void> = idle;
  openQueued: (runId: string, slot: string) => ComposerQueuedEdit | null = () => null;
  closeQueued: (runId: string) => void = () => {};
  editQueued: (runId: string, slot: string, edit: ComposerQueuedEdit) => Promise<void> = idle;
  moveQueued: (runId: string, before: string | null) => Promise<void> = idle;
  removeQueued: (runId: string) => Promise<void> = idle;
  decide: (thread: string, request: string, decision: ComposerApprovalDecision, feedback: string | null) => Promise<void> = idle;
  answer: (thread: string, request: string, answers: unknown, files: ComposerAnswerFiles[]) => Promise<void> = idle;
  dismissQuestion: (thread: string, request: string) => Promise<void> = idle;
  implement: (request: string, newChat: boolean) => Promise<ComposerChat | null> = idle;
  dismissPlan: (request: string) => void = () => {};
  answerSecret: (request: string, values: Record<string, string> | null) => Promise<void> = idle;
  refreshHandoff: (request: string) => void = () => {};
  answerHandoff: (request: string, selection?: string | null, prompt?: string | null, revision?: string | null) => Promise<void> = idle;
  act: (notice: string, action: string | null) => Promise<void> = idle;
  nextPrompt: () => string | null = () => null;
  onNextPrompt: (listener: () => void) => () => void = none;
  dismissNextPrompt: () => void = () => {};
  setGoal: (action: ComposerGoalAction) => Promise<void> = idle;
  stash: (text: string, slot: string | null) => Promise<string | null> = async () => null;
  unstash: (id: string, before: string) => Promise<{ generation: string; text: string; files: number; missing: string[] }> = idle;
  finishUnstash: (id: string, generation: string) => Promise<void> = idle;
  dropStashed: (id: string) => Promise<void> = idle;
  startSideChat: (text: string) => Promise<ComposerChat> = idle;
  fork: () => Promise<ComposerChat> = idle;
}

const nextIds = new Map<string, string>();
let nextNumber = 0;
const nextOf = (server: string, project: string | null) => `${server}-${project ?? ""}`;
export const NewChats = {
  id(server: string, project: string | null) {
    const of = nextOf(server, project);
    if (!nextIds.has(of)) {
      const number = nextNumber++;
      nextIds.set(of, `next-${of}${number > 0 ? `-${number}` : ""}`);
    }
    return nextIds.get(of)!;
  },
  known(server: string, project: string | null) {
    return nextIds.get(nextOf(server, project)) ?? null;
  },
  async handOver(server: string, from: string | null, to: string | null, observed: boolean) {
    const moved = this.known(server, from);
    if (moved) {
      nextIds.set(nextOf(server, to), moved);
      nextIds.delete(nextOf(server, from));
    }
    return { source: moved && observed && !from?.includes("#") ? this.id(server, from) : null, destination: this.known(server, to) };
  },
  async retire(server: string, project: string) {
    nextIds.delete(nextOf(server, project));
  },
};
