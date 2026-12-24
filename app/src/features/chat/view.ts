// One open chat on screen: its rows, how it stands, and what is open in it.
import { computed, signal, untracked, type Accessor, type Signal } from "nsh";
import { ChatFeed, type ChatFoldKind, type ChatMark, type ChatRow, type ChatRowBody, type ChatState } from "vanish-native";
import type { Asset } from "./assets";
import { chatKey, liveList, liveValue, type ChatRef, type LiveList } from "../../shell/api";

/** What a row of one kind holds. */
export type RowData<K extends ChatRowBody["kind"]> = Extract<ChatRowBody, { kind: K }>["data"];

/** Pictures shown large, with the ones beside them. */
export interface Gallery {
  images: readonly Asset[];
  at: number;
}

export interface ChatView {
  /** Null for the invented chats of tests. */
  readonly chat: ChatRef | null;
  readonly feed: ChatFeed;
  readonly rows: LiveList<ChatRow>;
  /** It stands in the right panel, not in the main area. */
  readonly embedded: boolean;
  state: Accessor<ChatState>;
  /** Opens or closes something; the row that was pressed stays where it is. */
  toggle(kind: ChatFoldKind, id: string): void;
  /** Told before anything opens or closes, so the list stops following its end. */
  hold: () => void;
  /** Scrolls to a row, loaded or not. */
  goTo: (key: string) => void;
  /** State of one row that lasts while its cell shows other rows. */
  kept<T>(name: string, first: T): Signal<T>;
  /** The user's messages, for the strip at the edge and the step from turn to turn. */
  marks: Accessor<readonly ChatMark[]>;
  /** What find looks for, and the match it is on. */
  found: Signal<{ query: string; item: string; occurrence: number } | null>;
  /** Counts how often find was asked for while it is open. */
  refind: Signal<number>;
  gallery: Signal<Gallery | null>;
  /** The turn the user wants to go back before, while the question stands. */
  rewinding: Signal<{ turn: number; text: string } | null>;
  /** What went wrong with the last action here. */
  error: Signal<string | null>;
}

// What a chat keeps while the app runs: which long messages are unfolded, which lines wrap.
const keptByChat = new Map<string, Map<string, Signal<unknown>>>();

export function openView(chat: ChatRef | null, feed: ChatFeed, embedded: boolean): ChatView {
  const id = chat ? chatKey(chat) : "";
  let held = keptByChat.get(id);
  if (!held || !chat) keptByChat.set(id, (held = new Map()));
  const states = held;
  const rows = liveList(feed);
  const view: ChatView = {
    chat,
    feed,
    rows,
    embedded,
    state: liveValue({ now: () => feed.state(), onChange: (listener) => feed.onState(listener) }),
    toggle(kind, id) {
      view.hold();
      feed.toggle(kind, id);
    },
    hold: () => {},
    goTo: () => {},
    kept<T>(name: string, first: T) {
      let state = states.get(name);
      if (!state) states.set(name, (state = signal<unknown>(first)));
      return state as Signal<T>;
    },
    // Which messages there are only changes with the rows.
    marks: computed(() => (rows.keys(), feed.marks())),
    found: signal<{ query: string; item: string; occurrence: number } | null>(null),
    refind: signal(0),
    gallery: signal<Gallery | null>(null),
    rewinding: signal<{ turn: number; text: string } | null>(null),
    error: signal<string | null>(null),
  };
  return view;
}

/** Runs an action of the chat; what goes wrong stands above the messages. */
export async function act(view: ChatView, failure: string, action: Promise<unknown>): Promise<boolean> {
  view.error.set(null);
  try {
    await action;
    return true;
  } catch (error) {
    const said = error instanceof Error ? error.message : String(error);
    view.error.set(said || failure);
    return false;
  }
}

/** Reads without listening. */
export const once = <T>(read: () => T): T => untracked(read);

/** The data of a branch made for one kind. Its cell may be given a row of another kind just before the branch goes. */
export function dataOf<B extends { kind: string }, K extends B["kind"]>(read: () => B, kind: K) {
  type Data = Extract<B, { kind: K; data: unknown }>["data"];
  let last: Data;
  return (): Data => {
    const now = read();
    if (now.kind === kind) last = (now as unknown as { data: Data }).data;
    return last;
  };
}
