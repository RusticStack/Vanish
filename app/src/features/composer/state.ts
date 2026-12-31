// What a composer knows beside its text, for each chat, kept while the app runs: switching
// chats or panels loses nothing.
import { batch, cleanup, signal, untracked, type Signal } from "nsh";
import { currentWindow } from "nsh/desktop";
import { draft, provideDraftDiscard, setDraft } from "../../shell/api";
import { newChat } from "../../shell/new-chat";
import type { AgentRequest, Composing, Modes, ModelSelection, Question, QueuedEdit, Target } from "./data";
import { forgetLater } from "./later";
import { EMPTY_ANSWER, TYPING_PAUSE, type AnswerDraft } from "./logic";

/** By the chat that the unsent one will be, so they go with it when it is set aside. */
const several = signal<ReadonlyMap<string, readonly ModelSelection[]>>(new Map());

/** The models that all get the first message of a new chat. None means the chosen one. */
export const severalModels = (target: Target) => (target.chat || target.projectId === null ? [] : (several().get(newChat(target).thread) ?? []));

export function setSeveralModels(target: Target, models: readonly ModelSelection[]) {
  const id = untracked(() => newChat(target).thread);
  several.update((now) => {
    const next = new Map(now);
    if (models.length > 0) next.set(id, models);
    else next.delete(id);
    return next;
  });
}

export interface Editing {
  runId: string;
  /** As it waits. */
  before: QueuedEdit;
  /** The model it is to have. */
  selection: ModelSelection | null;
  /** The modes it is to have; null where the server knows only those of the chat. */
  modes: Modes | null;
}

export interface ComposerState {
  key: string;
  /** Requests whose answer is on its way or arrived: they take no second one. */
  answered: Signal<ReadonlySet<string>>;
  /** Why the last answer to a request failed. */
  failures: Signal<ReadonlyMap<string, string>>;
  /** The request in front, when the user leafed to another one. */
  front: Signal<string | null>;
  /** The question in front, by request. */
  questionAt: Signal<ReadonlyMap<string, number>>;
  /** The chosen options, by request and question. */
  selected: Signal<ReadonlyMap<string, readonly string[]>>;
  /** Long requests shown tall. */
  expanded: Signal<boolean>;
  /** The queued message whose text is in the field. */
  editing: Signal<Editing | null>;
  /** The request folded away. */
  folded: Signal<string | null>;
  /** The next message starts the agent without the earlier ones. */
  fresh: Signal<boolean>;
  /** A long conversation goes out whole although summarizing it first is offered. */
  keepHistory: Signal<boolean>;
  sending: Signal<boolean>;
}

/** The composers of each window, the one used last at the end. */
const windows = new Map<string, Signal<readonly Composing[]>>();
const inWindow = () => {
  const window = currentWindow().id;
  let list = windows.get(window);
  if (!list) windows.set(window, (list = signal<readonly Composing[]>([])));
  return list;
};

/** A chat and its side chat each have a composer. The shortcuts belong to the one used last. */
export function hasKeys(data: Composing): () => boolean {
  const list = inWindow();
  return () => list().at(-1) === data;
}

/** Counts a composer in, as the one used last or not, until its component goes away. What it
 *  returns makes it the one used last. */
export function takeKeys(data: Composing, now: boolean): () => void {
  const list = inWindow();
  const others = () => untracked(list).filter((other) => other !== data);
  const take = () => {
    if (untracked(list).at(-1) !== data) list.set([...others(), data]);
  };
  if (now) take();
  else list.set([data, ...others()]);
  cleanup(() => list.set(others()));
  return take;
}

const states = new Map<string, ComposerState>();

provideDraftDiscard((key) => {
  forgetLater(key);
  const state = states.get(key);
  if (!state) return;
  const fresh = untracked(state.fresh);
  const keep = untracked(state.keepHistory);
  state.fresh.set(false);
  state.keepHistory.set(false);
  return () => {
    state.fresh.set(fresh);
    state.keepHistory.set(keep);
  };
});

export function composerState(key: string): ComposerState {
  let state = states.get(key);
  if (!state) {
    state = {
      key,
      answered: signal<ReadonlySet<string>>(new Set()),
      failures: signal<ReadonlyMap<string, string>>(new Map()),
      front: signal<string | null>(null),
      questionAt: signal<ReadonlyMap<string, number>>(new Map()),
      selected: signal<ReadonlyMap<string, readonly string[]>>(new Map()),
      expanded: signal(false),
      editing: signal<Editing | null>(null),
      folded: signal<string | null>(null),
      fresh: signal(false),
      keepHistory: signal(false),
      sending: signal(false),
    };
    states.set(key, state);
  }
  return state;
}

const withEntry = <K, V>(map: ReadonlyMap<K, V>, key: K, value: V | undefined) => {
  const next = new Map(map);
  if (value === undefined) next.delete(key);
  else next.set(key, value);
  return next;
};

/** The request on screen: the one the user went to, else the first that has no answer yet. */
export function frontRequest(state: ComposerState, requests: readonly AgentRequest[]): AgentRequest | undefined {
  const answered = state.answered();
  const chosen = requests.find((request) => request.id === state.front() && !answered.has(request.id));
  return chosen ?? requests.find((request) => !answered.has(request.id)) ?? requests[0];
}

/** Sends an answer once: a second one is refused until this one failed. */
export async function answerOnce(state: ComposerState, request: AgentRequest, send: () => Promise<void>): Promise<boolean> {
  if (untracked(state.answered).has(request.id)) return false;
  batch(() => {
    state.answered.update((all) => new Set(all).add(request.id));
    state.failures.update((all) => withEntry(all, request.id, undefined));
  });
  try {
    await send();
    return true;
  } catch (error) {
    batch(() => {
      state.answered.update((all) => {
        const next = new Set(all);
        next.delete(request.id);
        return next;
      });
      state.failures.update((all) => withEntry(all, request.id, error instanceof Error ? error.message : String(error)));
    });
    return false;
  }
}

/** Where the text of an answer is kept: like a draft, so that it outlives the app too. */
export const answerKey = (request: AgentRequest, question: Question) => `answer/${request.id}/${question.id}`;
const selectionKey = (request: AgentRequest, question: Question) => `${request.id}/${question.id}`;

export function answerDraft(data: Composing, state: ComposerState, request: AgentRequest, question: Question): AnswerDraft {
  const key = answerKey(request, question);
  const selected = state.selected().get(selectionKey(request, question));
  const text = draft(key);
  const files = question.allowCustomAnswer && data.filesOf(key).attachments().length > 0;
  return selected || text || files ? { selected: selected ?? [], text, files } : EMPTY_ANSWER;
}

export const questionIndex = (state: ComposerState, request: AgentRequest) => state.questionAt().get(request.id) ?? 0;
export const showQuestion = (state: ComposerState, request: AgentRequest, index: number) =>
  state.questionAt.update((all) => withEntry(all, request.id, index));

/** Chooses or, with several allowed, toggles an option. The typed text gives way to it. */
export function chooseOption(state: ComposerState, request: AgentRequest, question: Question, value: string) {
  const key = selectionKey(request, question);
  const before = untracked(state.selected).get(key) ?? [];
  const next = question.multiSelect ? (before.includes(value) ? before.filter((item) => item !== value) : [...before, value]) : [value];
  state.selected.update((all) => withEntry(all, key, next));
}

export function clearSelection(state: ComposerState, request: AgentRequest, question: Question) {
  const key = selectionKey(request, question);
  if (untracked(state.selected).has(key)) state.selected.update((all) => withEntry(all, key, undefined));
}

/** Typed answers that were not sent go back to the chat's own text, and their files with them. */
export function keepTypedAnswers(data: Composing, state: ComposerState, request: AgentRequest) {
  for (const question of request.question?.questions ?? []) {
    const key = answerKey(request, question);
    if (question.allowCustomAnswer) data.filesOf(key).moveToMessage();
    const text = untracked(() => draft(key)).trim();
    if (text) appendDraft(state.key, text);
    setDraft(key, "");
  }
}

export function dropTypedAnswers(request: AgentRequest) {
  for (const question of request.question?.questions ?? []) setDraft(answerKey(request, question), "");
}

/** Adds text under what is typed already. */
export function appendDraft(key: string, text: string) {
  setDraft(key, [untracked(() => draft(key)).trimEnd(), text].filter(Boolean).join("\n\n"));
}

/**
 * Holds back requests that arrive while the user types, so that a key meant for the text
 * never answers one. They show after a pause, or as soon as the text is left or sent.
 */
export function typingGate(asked: readonly AgentRequest[]) {
  const known = new Set(asked.map((request) => request.id));
  const held = signal<ReadonlySet<string>>(new Set());
  let typedAt = -Infinity;
  let timer: number | null = null;
  const release = () => {
    if (timer !== null) clearTimeout(timer);
    timer = null;
    if (untracked(held).size > 0) held.set(new Set());
  };
  const wait = () => {
    if (timer !== null) clearTimeout(timer);
    timer = setTimeout(release, TYPING_PAUSE);
  };
  return {
    held,
    release,
    typed() {
      typedAt = Date.now();
      if (untracked(held).size > 0) wait();
    },
    arrived(requests: readonly AgentRequest[]) {
      const fresh = requests.filter((request) => !known.has(request.id));
      for (const request of fresh) known.add(request.id);
      if (fresh.length === 0 || Date.now() - typedAt >= TYPING_PAUSE) return;
      held.update((all) => new Set([...all, ...fresh.map((request) => request.id)]));
      wait();
    },
  };
}
