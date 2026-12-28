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
  id: string;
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
  onAttachments: (listener: (value: ComposerAttachment[]) => void) => () => void = none;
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
  onStatus: (listener: (value: ComposerStatus) => void) => () => void = none;
  turn: () => ComposerTurn = () => ({ phase: "idle", runId: null, canSteer: false, stopTimedOut: false, canResume: false });
  onTurn: (listener: (value: ComposerTurn) => void) => () => void = none;
  requests: () => (ComposerRequest)[] = () => [];
  onRequests: (listener: (value: (ComposerRequest)[]) => void) => () => void = none;
  queue: () => (ComposerQueuedMessage)[] = () => [];
  onQueue: (listener: (value: (ComposerQueuedMessage)[]) => void) => () => void = none;
  goal: () => ComposerGoal | null = () => null;
  onGoal: (listener: (value: ComposerGoal | null) => void) => () => void = none;
  notices: () => (ComposerNotice)[] = () => [];
  onNotices: (listener: (value: (ComposerNotice)[]) => void) => () => void = none;
  context: () => ComposerContextUse | null = () => null;
  onContext: (listener: (value: ComposerContextUse | null) => void) => () => void = none;
  compaction: () => number | null = () => null;
  onCompaction: (listener: (value: number | null) => void) => () => void = none;
  providers: () => (ComposerProvider)[] = () => [];
  onProviders: (listener: (value: (ComposerProvider)[]) => void) => () => void = none;
  favorites: () => (string)[] = () => [];
  onFavorites: (listener: (value: (string)[]) => void) => () => void = none;
  choice: () => ComposerChoice = () => ({ selection: null, runtimeMode: "full-access", interactionMode: "default" });
  onChoice: (listener: (value: ComposerChoice) => void) => () => void = none;
  switchable: () => (string)[] = () => [];
  onSwitchable: (listener: (value: (string)[]) => void) => () => void = none;
  machines: () => (ComposerMachine)[] = () => [];
  onMachines: (listener: (value: (ComposerMachine)[]) => void) => () => void = none;
  attachments: () => (ComposerAttachment)[] = () => [];
  onAttachments: (listener: (value: (ComposerAttachment)[]) => void) => () => void = none;
  stashed: () => (ComposerStashed)[] = () => [];
  onStashed: (listener: (value: (ComposerStashed)[]) => void) => () => void = none;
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
  onSkills: (listener: (value: string | null) => void) => () => void = none;
  suggest: (marker: ComposerSuggestionMarker, query: string, atStart: boolean, skills: boolean) => Promise<(ComposerSuggestion)[]> = idle;
  send: (message: ComposerMessage) => Promise<ComposerChat> = idle;
  stage = async (message: ComposerMessage, _models: ComposerModelSelection[]) => message.id;
  startLike: (thread: string) => void = () => {};
  sendToModels: (message: ComposerMessage, models: ComposerModelSelection[]) => Promise<(string | null)[]> = idle;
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
  onNextPrompt: (listener: (value: string | null) => void) => () => void = none;
  dismissNextPrompt: () => void = () => {};
  setGoal: (action: ComposerGoalAction) => Promise<void> = idle;
  stash: (text: string, slot: string | null) => Promise<string | null> = async () => null;
  unstash: (id: string) => Promise<string> = idle;
  dropStashed: (id: string) => Promise<void> = idle;
  startSideChat: (text: string) => Promise<ComposerChat> = idle;
  fork: () => Promise<ComposerChat> = idle;
}

const nextIds = new Map<string, string>();
const nextOf = (server: string, project: string | null) => `${server}-${project ?? ""}`;
export const NewChats = {
  id(server: string, project: string | null) {
    const of = nextOf(server, project);
    if (!nextIds.has(of)) nextIds.set(of, `next-${of}${nextIds.size > 0 ? `-${nextIds.size}` : ""}`);
    return nextIds.get(of)!;
  },
  handOver(server: string, from: string | null, to: string | null) {
    nextIds.set(nextOf(server, to), this.id(server, from));
    nextIds.delete(nextOf(server, from));
  },
};
