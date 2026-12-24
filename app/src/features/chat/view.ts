// One open chat on screen: its rows, how it stands, and what is open in it.
import { computed, signal, untracked, type Accessor, type Signal } from "nsh";
import { ChatFeed, type ChatFoldKind, type ChatMark, type ChatRow, type ChatRowBody, type ChatState } from "vanish-native";
import type { Asset } from "./assets";
import { instanceState } from "../../shell/instance";
import { attempt, chatKey, liveList, type ChatRef, type LiveList } from "../../shell/api";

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
  /** The chat goes from the screen. */
  end(): void;
  /** Opens or closes something; the row that was pressed stays where it is. */
  toggle(kind: ChatFoldKind, id: string): void;
  /** Told before anything opens or closes, so the list stops following its end. */
  hold: () => void;
  /** Scrolls to a loaded row, a little below the top edge. */
  goTo: (key: string, how?: { above?: number; animated?: boolean }) => void;
  /** State of one row that lasts while its cell shows other rows. */
  kept<T>(name: string, first: T): Signal<T>;
  /** The user's messages, for the strip at the edge and the step from turn to turn. */
  marks: Accessor<readonly ChatMark[]>;
  /** How wide the column of messages is. */
  column: Signal<number>;
  /** It has room for the actions of a message beside it. */
  wide: Accessor<boolean>;
  /** Find is open: the list neither follows its end nor loads more by itself. */
  finding: Signal<boolean>;
  /** What find looks for, and the match it is on. */
  found: Signal<{ query: string; item: string; occurrence: number } | null>;
  /** A message to go to, by item id, and the text to mark in it for a moment. */
  wanted: Signal<{ item: string; quote?: string } | null>;
  /** Counts how often find was asked for while it is open. */
  refind: Signal<number>;
  gallery: Signal<Gallery | null>;
  /** The turn the user wants to go back before, while the question stands. */
  rewinding: Signal<{ message: string; turn: number } | null>;
  /** The background work that was told to stop, until it has or time is up. */
  stopped: Signal<readonly string[] | null>;
}

// What a chat keeps while the app runs: which long messages are unfolded, which lines wrap.
const keptByChat = new Map<string, Map<string, Signal<unknown>>>();

export function openView(chat: ChatRef | null, feed: ChatFeed, embedded: boolean): ChatView {
  const id = chat ? chatKey(chat) : "";
  let held = keptByChat.get(id);
  if (!held || !chat) keptByChat.set(id, (held = new Map()));
  const states = held;
  const rows = liveList(feed);
  const { state, end } = instanceState({ onChange: (hear) => feed.onState(hear), dispose: () => feed.dispose() }, () => feed.state());
  const column = signal(736);
  const view: ChatView = {
    chat,
    feed,
    rows,
    embedded,
    state,
    end,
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
    column,
    wide: computed(() => column() >= 592),
    finding: signal(false),
    found: signal<{ query: string; item: string; occurrence: number } | null>(null),
    wanted: signal<{ item: string; quote?: string } | null>(null),
    refind: signal(0),
    gallery: signal<Gallery | null>(null),
    rewinding: signal<{ message: string; turn: number } | null>(null),
    stopped: signal<readonly string[] | null>(null),
  };
  return view;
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
