// The composer's part of the stand-in, in step with ext/vanish-native/src/composer: it has nothing
// to show, `fixture.ts` does.
import type { SidebarMark } from "./sidebar";
import type { Provider } from "./types";

export type ComposerRuntimeMode = "approval-required" | "auto-accept-edits" | "auto" | "full-access";

export interface ComposerModeLimit {
  mode: ComposerRuntimeMode;
  why: string;
}

export interface ComposerPastedKey {
  name: string;
  value: string;
}

export type ComposerInteractionMode = "default" | "plan";

export interface ComposerChat {
  server: string;
  thread: string;
}

export interface ComposerStatus {
  connected: boolean;
  server: string;
  givenUp: boolean;
  reason?: string | null;
  blocked?: string | null;
  started: boolean;
}

export interface ComposerChoice {
  selection?: ComposerModelSelection | null;
  runtimeMode: ComposerRuntimeMode;
  interactionMode: ComposerInteractionMode;
}

export interface ComposerOptionValue {
  id: string;
  value: string;
}

export interface ComposerModelSelection {
  instanceId: string;
  model: string;
  options: (ComposerOptionValue)[];
}

export interface ComposerOptionChoice {
  id: string;
  label: string;
  description?: string | null;
}

export type ComposerOptionType = "select" | "boolean";

export type ComposerOptionRole = "reasoning" | "mode";

export interface ComposerModelOption {
  id: string;
  label: string;
  type: ComposerOptionType;
  role?: ComposerOptionRole | null;
  choices: (ComposerOptionChoice)[];
  defaultValue?: string | null;
}

export interface ComposerModel {
  slug: string;
  name: string;
  subProvider?: string | null;
  isNew: boolean;
  isLegacy: boolean;
  options: (ComposerModelOption)[];
}

export interface ComposerUsageWindow {
  id: string;
  label: string;
  usedPercent: number;
  resetsAt?: number | null;
}

export interface ComposerProvider {
  instanceId: string;
  driver?: Provider | null;
  label: string;
  problem?: string | null;
  models: (ComposerModel)[];
  runtimeModes: (ComposerRuntimeMode)[];
  supportsPlan: boolean;
  limits: (ComposerUsageWindow)[];
}

export interface ComposerContextUse {
  usedTokens: number;
  maxTokens?: number | null;
}

export type ComposerTurnPhase = "idle" | "starting" | "running" | "stopping";

export interface ComposerTurn {
  phase: ComposerTurnPhase;
  runId?: string | null;
  canSteer: boolean;
  stopTimedOut: boolean;
  canResume: boolean;
}

export type ComposerAttachmentKind = "image" | "file";

export type ComposerAttachmentState = "preparing" | "uploading" | "ready" | "failed";

export interface ComposerAttachment {
  id: string;
  name: string;
  kind: ComposerAttachmentKind;
  sizeBytes: number;
  preview?: string | null;
  text: boolean;
  state: ComposerAttachmentState;
  progress?: number | null;
  problem?: string | null;
}

export interface ComposerFileText {
  text: string;
  cut: boolean;
}

export interface ComposerQueuedMessage {
  runId: string;
  text: string;
  attachments: (ComposerAttachment)[];
  from?: string | null;
  automation?: string | null;
  held?: string | null;
  saving: boolean;
}

export interface ComposerGoal {
  title: string;
  objective: string;
  progress: string;
  active: boolean;
  canResume: boolean;
  canClear: boolean;
}

export type ComposerGoalAction = "resume" | "clear";

export type ComposerNoticeTone = "info" | "warning" | "error";

export interface ComposerNoticeAction {
  id: string;
  label: string;
}

export interface ComposerNotice {
  id: string;
  tone: ComposerNoticeTone;
  title: string;
  detail?: string | null;
  actions: (ComposerNoticeAction)[];
  dismissible: boolean;
}

export type ComposerApprovalDecision = "accept" | "acceptForSession" | "acceptAlways" | "decline" | "cancel";

export interface ComposerApprovalOption {
  decision: ComposerApprovalDecision;
  label: string;
  warning?: string | null;
}

export interface ComposerTextMark {
  line: number;
  start: number;
  end: number;
  label: string;
}

export interface ComposerApproval {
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

export interface ComposerQuestionChoice {
  label: string;
  description: string;
  value: string;
  preview?: string | null;
}

export interface ComposerQuestion {
  id: string;
  header: string;
  question: string;
  options: (ComposerQuestionChoice)[];
  multiSelect: boolean;
  minSelections?: number | null;
  allowCustomAnswer: boolean;
  initialAnswer?: string | null;
  required?: boolean | null;
}

export interface ComposerQuestionSet {
  questions: (ComposerQuestion)[];
  dismissible: boolean;
}

export interface ComposerProposedPlan {
  title: string;
  markdown: string;
}

export interface ComposerSecretField {
  name: string;
  label: string;
  placeholder?: string | null;
  secret: boolean;
  optional: boolean;
}

export interface ComposerSecretAsk {
  label: string;
  reason: string;
  url?: string | null;
  fields: (ComposerSecretField)[];
  toFile: boolean;
}

export interface ComposerHandoffProject {
  id: string;
  title: string;
  path: string;
}

export interface ComposerHandoffPlace {
  environmentId: string;
  label: string;
  problem?: string | null;
  projects: (ComposerHandoffProject)[];
  addTo?: string | null;
}

export interface ComposerHandoffAsk {
  places?: (ComposerHandoffPlace)[] | null;
}

export interface ComposerRequest {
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

export type ComposerSuggestionMarker = "@" | "$" | "/";

export type ComposerSuggestionKind = "file" | "folder" | "thread" | "model" | "skill" | "command" | "app";

export type ComposerSuggestionAction = "model" | "side" | "fork" | "clear" | "secret" | "limits";

export interface ComposerSuggestion {
  id: string;
  kind: ComposerSuggestionKind;
  label: string;
  detail?: string | null;
  badge?: string | null;
  insert: string;
  action?: ComposerSuggestionAction | null;
  disabled?: string | null;
}

export type ComposerDelivery = "auto" | "queue" | "steer";

export type ComposerWorkspaceMode = "local" | "worktree";

export interface ComposerWorkspace {
  mode: ComposerWorkspaceMode;
  branch?: string | null;
  worktreePath?: string | null;
  startFromOrigin: boolean;
  repositories?: (string)[] | null;
  repositoriesBranch?: string | null;
}

export interface ComposerGroup {
  id: string;
  name: string;
  icon?: SidebarMark | null;
}

export interface ComposerMessage {
  text: string;
  attachments: (string)[];
  selection?: ComposerModelSelection | null;
  runtimeMode: ComposerRuntimeMode;
  interactionMode: ComposerInteractionMode;
  delivery: ComposerDelivery;
  freshContext: boolean;
  compactFirst: boolean;
  contexts: unknown;
  workspace?: ComposerWorkspace | null;
  group?: ComposerGroup | null;
}

export interface ComposerStashed {
  id: string;
  snippet: string;
  files: number;
  at: number;
}

export interface ComposerMachine {
  server: string;
  label: string;
  connected: boolean;
  projectId?: string | null;
}

export interface ComposerWindow {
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

export interface ComposerAnswerFiles {
  question: string;
  slot: string;
}

export interface ComposerQueuedEdit {
  text: string;
  contexts: unknown;
  selection?: ComposerModelSelection | null;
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

export interface ComposerPlace {
  server: string;
  thread?: string;
  project?: string;
}

export class Composer {
  constructor(_server: string, _thread: string | null, _project: string | null) {}
  static chatLink = (thread: string, title: string) => `[${title}](vanish-context://v1/thread/thread_${thread})`;
  static handOver = (_from: ComposerPlace, _to: ComposerPlace) => {};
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
  suggest: (marker: ComposerSuggestionMarker, query: string, atStart: boolean, skills: boolean) => Promise<(ComposerSuggestion)[]> = idle;
  send: (message: ComposerMessage) => Promise<ComposerChat> = idle;
  startLike: (thread: string) => void = () => {};
  sendToModels: (message: ComposerMessage, models: ComposerModelSelection[]) => Promise<(string | null)[]> = idle;
  stop: () => Promise<void> = idle;
  resume: () => Promise<void> = idle;
  sendQueued: (runId: string) => Promise<void> = idle;
  openQueued: (runId: string, slot: string) => ComposerQueuedEdit | null = () => null;
  editQueued: (runId: string, slot: string, edit: ComposerQueuedEdit) => Promise<void> = idle;
  moveQueued: (runId: string, before: string | null) => Promise<void> = idle;
  removeQueued: (runId: string) => Promise<void> = idle;
  decide: (thread: string, request: string, decision: ComposerApprovalDecision, feedback: string | null) => Promise<void> = idle;
  answer: (thread: string, request: string, answers: unknown, files: ComposerAnswerFiles[]) => Promise<void> = idle;
  dismissQuestion: (thread: string, request: string) => Promise<void> = idle;
  implement: (request: string, newChat: boolean) => Promise<ComposerChat | null> = idle;
  dismissPlan: (request: string) => void = () => {};
  answerSecret: (request: string, values: Record<string, string> | null) => Promise<void> = idle;
  answerHandoff: (request: string, environmentId: string | null, projectId: string | null) => Promise<void> = idle;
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
