// What the composer reads and asks, by the names of vanish-contracts. A module of vanish-native
// fills it in; `fixture.ts` does with invented data for tests and pictures.
import type { ComposerHandoffAsk as HandoffAsk, ComposerHandoffPlace as HandoffPlace } from "vanish-native";
import type { ChatRef, DraftContext, DraftFile, Provider } from "../../shell/api";
import type { DraftGroup } from "../../shell/draft-group";
import type { WorkspaceChoice } from "../../shell/git";

export type RuntimeMode = "approval-required" | "auto-accept-edits" | "auto" | "full-access";
export type InteractionMode = "default" | "plan";

/** What a message is sent with, beside its model. */
export interface Modes {
  runtimeMode: RuntimeMode;
  interactionMode: InteractionMode;
}

/** A chat, or the new chat of a project. */
export interface Target {
  chat: ChatRef | null;
  server: string;
  projectId: string | null;
}

interface OptionChoice {
  id: string;
  label: string;
  description: string | null;
}

/** Something a model lets one choose. The value of a boolean option is "true" or "false". */
export interface ModelOption {
  id: string;
  label: string;
  type: "select" | "boolean";
  role: "reasoning" | null;
  choices: readonly OptionChoice[];
  defaultValue: string | null;
}

export interface Model {
  slug: string;
  name: string;
  /** The vendor behind a model that a provider resells. */
  isNew: boolean;
  isLegacy: boolean;
  options: readonly ModelOption[];
}

/** A provider signed in with one account. */
export interface ProviderInstance {
  instanceId: string;
  /** Null for the replay agent, which has no mark. */
  driver: Provider | null;
  label: string;
  /** Why its models cannot be used now: "Not signed in". */
  problem: string | null;
  models: readonly Model[];
  runtimeModes: readonly RuntimeMode[];
  supportsPlan: boolean;
  limits: readonly UsageWindow[];
}

interface OptionValue {
  id: string;
  value: string;
}

export interface ModelSelection {
  instanceId: string;
  model: string;
  options: readonly OptionValue[];
}

/** A limit of the account, as the official program reports it. */
export interface UsageWindow {
  id: string;
  label: string;
  usedPercent: number;
  /** Epoch milliseconds. */
  resetsAt: number | null;
}

export interface ContextUse {
  usedTokens: number;
  maxTokens: number | null;
  /** The agent can say what fills it. */
  tellsParts: boolean;
}

/** Something that fills the context, such as the agent's tools. */
export interface ContextPart {
  name: string;
  tokens: number;
  /** What it is made of, where the agent says so. */
  items: readonly { name: string; tokens: number }[];
}

type TurnPhase = "idle" | "starting" | "running" | "stopping";

export interface AgentLine {
  tone: "finished" | "working" | "waiting" | "failed" | "stopped" | "unknown";
  title: string;
  detail: string;
  explanation: string;
  releaseAfterRun?: string | null;
}

export interface Turn {
  phase: TurnPhase;
  /** A message can reach the running turn. */
  canSteer: boolean;
  /** Stop did not work for a while: it can be pressed again. */
  stopTimedOut: boolean;
  /** The last turn was cut off, or the queue is held: Send with nothing typed goes on. */
  canResume: boolean;
}

export interface QueuedMessage {
  runId: string;
  text: string;
  attachments: readonly Attachment[];
  /** Who wrote it, when not the user: an automation or another agent. */
  from: string | null;
  /** The automation that wrote it. */
  automation: string | null;
  /** Its permissions, and whether it plans or builds, each where the chat has another one by now. */
  runtimeMode: RuntimeMode | null;
  interactionMode: InteractionMode | null;
  /** Null when it can be sent now, else why not. */
  held: string | null;
  /** Still on its way to the server. */
  saving: boolean;
}

export interface Goal {
  title: string;
  objective: string;
  /** "12k / 200k tokens · 5m · 3 checks". */
  progress: string;
  active: boolean;
  canResume: boolean;
  canClear: boolean;
}

/** Something to know before sending, with what can be done about it. */
export interface Notice {
  id: string;
  tone: "info" | "warning" | "error";
  title: string;
  detail: string | null;
  actions: readonly { id: string; label: string }[];
  dismissible: boolean;
}

export type ApprovalDecision = "accept" | "acceptForSession" | "acceptAlways" | "decline" | "cancel";

interface ApprovalOption {
  decision: ApprovalDecision;
  label: string;
  warning: string | null;
}

/** A part of a text shown as a label in its place: an invisible character by its name. */
export interface TextMark {
  line: number;
  start: number;
  end: number;
  label: string;
}

interface Approval {
  /** "Command approval". */
  title: string;
  /** The app or background task that asks. */
  appName: string | null;
  text: string;
  /** Draws the text as code, in this language. */
  language: string | null;
  marks: readonly TextMark[];
  /** The change as a unified diff, when the provider sent it. */
  patch: string | null;
  reason: string | null;
  /** Why it asks although everything is allowed. */
  whyAsked: string | null;
  options: readonly ApprovalOption[];
  /** A decline can carry what the user typed. */
  supportsFeedback: boolean;
}

interface QuestionChoice {
  label: string;
  description: string;
  value: string;
  /** Markdown shown under the choice. */
  preview: string | null;
}

export interface Question {
  id: string;
  header: string;
  question: string;
  options: readonly QuestionChoice[];
  multiSelect: boolean;
  minSelections: number | null;
  allowCustomAnswer: boolean;
  required: boolean | null;
}

interface QuestionSet {
  questions: readonly Question[];
  /** It can be closed without an answer. */
  dismissible: boolean;
}

interface ProposedPlan {
  title: string;
  markdown: string;
}

interface SecretField {
  name: string;
  label: string;
  placeholder: string | null;
  secret: boolean;
  optional: boolean;
}

interface SecretAsk {
  label: string;
  reason: string;
  /** The page where the secret is made. */
  url: string | null;
  fields: readonly SecretField[];
  /** The agent's commands can read it from a private file; else it never sees it. */
  toFile: boolean;
}

export type { HandoffPlace };

/** One thing the agent waits for. Exactly one of the parts after `problem` is set. */
export interface AgentRequest {
  id: string;
  chat: ChatRef;
  /** The title of the child chat that asks; null for this one. */
  from: string | null;
  /** Why it can no longer be answered: its process is gone. */
  problem: string | null;
  approval: Approval | null;
  question: QuestionSet | null;
  plan: ProposedPlan | null;
  secret: SecretAsk | null;
  handoff: HandoffAsk | null;
}

/** Answers by question id. A question left out was not answered. */
export type Answers = Record<string, string | readonly string[]>;

export interface Attachment {
  id: string;
  preparedId?: string | null;
  name: string;
  kind: "image" | "file";
  sizeBytes: number;
  /** A picture to show: an address for `Image`. */
  preview: string | null;
  /** Its text can be looked at. */
  text: boolean;
  state: "preparing" | "uploading" | "ready" | "failed";
  /** 0 to 100 while uploading. */
  progress: number | null;
  problem: string | null;
}

export type SuggestionKind = "file" | "folder" | "thread" | "model" | "skill" | "command" | "app";

export interface Suggestion {
  id: string;
  kind: SuggestionKind;
  label: string;
  detail: string | null;
  badge: string | null;
  /** What takes the place of the typed word. */
  insert: string;
  /** What the app does instead of inserting. */
  action: "model" | "side" | "fork" | "clear" | "secret" | "limits" | null;
  /** Why it cannot be chosen now. */
  disabled: string | null;
}

/** The files of one text. */
export interface Files {
  attachments(): readonly Attachment[];
  /** Resolves to text for the message: links to folders, and to files too large to send, on a
   *  machine that has them. Empty when everything was attached. */
  attach(files: readonly NewFile[]): Promise<string>;
  detach(id: string): void;
  retryAttachment(id: string): void;
  /** The start of a file's text; `cut` when the file goes on. */
  fileText(id: string): Promise<{ text: string; cut: boolean }>;
}

/** The files of an answer, or of a waiting message that is edited. */
export interface SlotFiles extends Files {
  /** Synchronous snapshot for a queued edit. Null while new files are still being read. */
  editFileIds(): readonly string[] | null;
  clear(): void;
  /** The text went into the chat's next message: its files do too. */
  moveToMessage(): void;
}

/** A waiting message as the user edits it. */
export interface QueuedEdit {
  text: string;
  contexts: readonly DraftContext[];
  /** The model it waits with; for saving, null keeps it. */
  selection: ModelSelection | null;
  /** The same for its modes. Null too where the server knows only those of the chat. */
  modes: Modes | null;
}

export type Delivery = "auto" | "queue" | "steer";

export interface Outgoing extends Modes {
  /** The saved attempt to check before sending an offline message. */
  resume: string | null;
  text: string;
  attachments: readonly string[];
  selection: ModelSelection | null;
  delivery: Delivery;
  /** The agent starts without the earlier messages. */
  freshContext: boolean;
  /** The conversation is summarized before this message is read. */
  compactFirst: boolean;
  /** It was sent while its computer could not be reached: the chat keeps the modes it has by now. */
  wasAway: boolean;
  /** Comments, terminal excerpts and files that go with it. */
  contexts: readonly DraftContext[];
  /** Where a new chat works; null for a chat that has begun. */
  workspace: WorkspaceChoice | null;
  /** The thread group a new chat starts in. */
  group: DraftGroup | null;
}

/** A message put aside, with its attachments. */
export interface Stashed {
  id: string;
  /** The start of its text. */
  snippet: string;
  files: number;
  /** Epoch milliseconds. */
  at: number;
}

/** A machine a new chat can start on. */
export interface Machine {
  server: string;
  label: string;
  connected: boolean;
  /** The same repository on that machine; null when it has none. */
  projectId: string | null;
}

/** How the server of a target can be reached. */
export interface Reach {
  label: string;
  /** Not connected, and it stays so until the user tries again. */
  givenUp: boolean;
  /** Why it cannot be reached. */
  reason: string | null;
  /** It is another computer, which the user can switch off here. */
  remote: boolean;
}

/** Everything the composer needs of one target, with the files of its next message. Reads are
 *  signals; a command rejects with the text to show. */
export interface Composing extends Files {
  /** False while the server cannot be reached. */
  connected(): boolean;
  server(): Reach;
  /** Tries again at once. */
  reconnect(): void;
  /** Stops using the server: its projects and chats go out of sight. */
  disconnect(): Promise<void>;
  /** Why nothing can be sent now: "Messages loading". */
  blocked(): string | null;
  agent(): AgentLine | null;
  releaseSession(after: string): Promise<void>;
  turn(): Turn;
  /** What a message does while the agent runs. */
  followUp(): "steer" | "queue";
  requests(): readonly AgentRequest[];
  queue(): readonly QueuedMessage[];
  goal(): Goal | null;
  /** What the user may want to write next, as the provider expects it. */
  nextPrompt(): string | null;
  dismissNextPrompt(): void;
  notices(): readonly Notice[];
  context(): ContextUse | null;
  /** What fills the context, the largest first; null while no agent runs that could say it. */
  contextParts(): Promise<readonly ContextPart[] | null>;
  /** How many tokens the next message would send again although the provider forgot them: worth
   *  summarizing first. Null when it is not. */
  compaction(): number | null;
  providers(): readonly ProviderInstance[];
  /** Models marked with a star, as `instance/slug`. */
  favorites(): readonly string[];
  setFavorite(model: string, on: boolean): Promise<void>;
  selection(): ModelSelection | null;
  runtimeMode(): RuntimeMode;
  interactionMode(): InteractionMode;
  /** Every machine, for a new chat. */
  machines(): readonly Machine[];
  /** The machine of its project with the most room, when the user lets Vanish choose it. */
  leastBusy(): Promise<string | null>;
  /** The chat has begun: its provider stays, unless the session can be handed over. */
  started(): boolean;
  /** A new chat starts with the model and mode of this chat, unless its project has its own or
   *  the user chooses others. */
  startLike(chat: ChatRef): void;
  /** Whether this chat can go on with another account or provider. */
  canSwitchTo(instanceId: string): boolean;
  /** The permission modes that the user's own settings of the agent turn off here, and why. */
  modeLimits(): Promise<readonly { mode: RuntimeMode; why: string }[]>;

  /** What the user wrote in this chat, newest first. Older messages are loaded for it. */
  history(before: number): Promise<string | null>;

  /** The files of another text of this chat, by the key of its draft. */
  filesOf(slot: string): SlotFiles;

  /** Whether a pasted text has a key or password of a known form in it. */
  hasKey(text: string): boolean;
  /** A pasted text that is one key and nothing else, with the usual name of its kind. */
  onlyKey(text: string): { name: string; value: string } | null;
  /** A pasted address of a chat as the message names the chat. */
  pastedChat(text: string): string | null;
  /** Keeps the keys of a text in private files that the agent's commands can read for 24 hours.
   *  Resolves to the text with the files' names in their place. */
  secure(text: string): Promise<string>;
  /** The same for one value under a name; resolves to the text for the message. */
  storeSecret(name: string, value: string): Promise<string>;

  /** When the skills and commands of the chat's folder were last found to be others: what `suggest`
   *  answered before can be out of date then. Null before they are known. */
  skillsRead(): string | null;
  /** The worktree a new chat is to work in; null for the project's own folder. */
  workIn(worktree: string | null): void;
  /** `marker` is the character that opened the list, `query` what follows it. */
  suggest(marker: Marker, query: string, atStart: boolean): Promise<readonly Suggestion[]>;
  /** What the file of a skill tells the agent. */
  skillText(name: string): Promise<string>;

  setSelection(selection: ModelSelection): Promise<void>;
  setRuntimeMode(mode: RuntimeMode): Promise<void>;
  setInteractionMode(mode: InteractionMode): Promise<void>;

  /** Persist before dispatch. A retry gets the id already known to the server. */
  stage(message: Outgoing, models: readonly ModelSelection[], deferred: boolean): Promise<string>;
  /** Resolves to the chat: a new one when the target was a new chat. */
  send(id: string): Promise<ChatRef>;
  /** The first message to several models at once, each in a chat of its own. Resolves to why it
   *  did not arrive, for each of them; null where it did. */
  sendToModels(id: string): Promise<readonly (string | null)[]>;
  stop(): Promise<void>;
  resume(): Promise<void>;

  sendQueued(runId: string): Promise<void>;
  /** Its files are in `slot` from then on, and it is not sent before it is saved or closed. Null
   *  when it no longer waits or the client cannot hold it. */
  openQueued(runId: string, slot: string): QueuedEdit | null;
  /** It is no longer edited, and goes out as it was. */
  closeQueued(runId: string): void;
  editQueued(runId: string, slot: string, edit: QueuedEdit): Promise<void>;
  /** In front of another one, or null for the end. */
  moveQueued(runId: string, before: string | null): Promise<void>;
  removeQueued(runId: string): Promise<void>;

  decide(request: AgentRequest, decision: ApprovalDecision, feedback: string | null): Promise<void>;
  /** `files` says in which slot the files of a question are. */
  answer(request: AgentRequest, answers: Answers, files: readonly { question: string; slot: string }[]): Promise<void>;
  dismissQuestion(request: AgentRequest): Promise<void>;
  /** Starts the work a plan describes, here or in a new chat. */
  implement(request: AgentRequest, newChat: boolean): Promise<ChatRef | null>;
  /** Puts a plan away; it stays in the chat. */
  dismissPlan(request: AgentRequest): Promise<void>;
  /** Null declines. */
  answerSecret(request: AgentRequest, values: Record<string, string> | null): Promise<void>;
  refreshHandoff(request: AgentRequest): void;
  /** Null declines. */
  answerHandoff(request: AgentRequest, selection: string | null, prompt?: string | null, revision?: string | null): Promise<void>;

  act(notice: string, action: string | null): Promise<void>;
  setGoal(action: "resume" | "clear"): Promise<void>;

  /** Newest first, the same for all chats. */
  stashed(): readonly Stashed[];
  /** Puts the text and the attachments aside. Resolves to the id they have there. */
  stash(text: string, slot: string | null): Promise<string | null>;
  /** Takes back the files, returning only text that still needs to be added to the draft. */
  unstash(id: string, before: string): Promise<{ generation: string; text: string; files: number; missing: readonly string[] }>;
  finishUnstash(id: string, generation: string): Promise<void>;
  dropStashed(id: string): Promise<void>;

  /** Opens a chat beside this one with its context. */
  startSideChat(text: string): Promise<ChatRef>;
  fork(): Promise<ChatRef>;
}

/** `:` lists the skills as `$` does, and puts what the chosen one says into the message. */
export type Marker = "@" | "$" | "/" | ":";

/** A file of this computer, picked or pasted bytes, a text too long for the message, or a file made
 *  in the app. */
export type NewFile = { file: File } | { name: string; text: string } | DraftFile;

let open: ((target: Target) => Composing) | null = null;

/** Set once at startup. */
export function provideComposing(source: (target: Target) => Composing) {
  open = source;
}

export function composing(target: Target): Composing {
  if (!open) throw new Error("no composer data provided");
  return open(target);
}
