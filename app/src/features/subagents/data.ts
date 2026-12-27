// The chats and agents that belong to a chat. Rust works them out; tests and pictures bring
// invented ones.
import { computed, effect, signal, untracked, type Accessor } from "nsh";
import { AgentsAtWorkFeed, AgentsFeed, FamilyFeed, Live, type AgentsAtWork, type AgentsSummary, type ChatFamily, type FamilyRow } from "vanish-native";
import { liveList, type ChatRef, type LiveList } from "../../shell/api";
import { followInstance } from "../../shell/instance";
import { fixtureAgents, fixtureAtWork, fixtureFamily } from "./fixture";

export type { AgentsAtWork, ChatFamily, FamilyKind, FamilyRow, FamilyTone } from "vanish-native";

interface Rows {
  /** Opens or closes what is below a workflow or a phase. */
  toggle(key: string, open: boolean): void;
  stop(key: string): Promise<void>;
}

/** What is beside one chat, for the thread panel. */
export interface Family extends Rows {
  state: Accessor<ChatFamily>;
  /** Gives what a fork found out to the chat it came from. */
  mergeBack(): Promise<void>;
  disconnect(): Promise<void>;
}

/** The agents of one chat, for the tab Subagents. */
export interface Agents extends Rows {
  rows: LiveList<FamilyRow>;
  summary: Accessor<AgentsSummary>;
  /** The server did not say everything it knows. */
  failed: Accessor<boolean>;
  retry(): void;
}

/** Who works for one chat right now, for the strip above its message field. */
export interface AtWork {
  state: Accessor<AgentsAtWork>;
  stop(key: string): Promise<void>;
}

/** Asks for the rest whenever the rows lack something the server knows. */
function complete(incomplete: () => boolean, ask: () => Promise<void>) {
  const wanted = computed(incomplete);
  const failed = signal(false);
  let busy = false;
  const run = async () => {
    if (busy) return;
    busy = true;
    try {
      do await ask();
      while (untracked(wanted));
      failed.set(false);
    } catch (error) {
      console.warn("the chats beside this one could not be read", error);
      failed.set(true);
    }
    busy = false;
  };
  effect(() => {
    if (wanted()) void run();
  });
  return { failed, retry: () => void run() };
}

/** Follows a chat while the caller lives. */
export function openFamily(chat: ChatRef): Family {
  if (Live.fixtures()) return fixtureFamily(chat);
  const feed = new FamilyFeed(chat.server, chat.thread);
  const state = followInstance(feed);
  complete(() => state().incomplete, () => feed.complete());
  return {
    state,
    toggle: (key, open) => feed.toggle(key, open),
    stop: (key) => feed.stop(key),
    mergeBack: () => feed.mergeBack(),
    disconnect: () => feed.disconnect(),
  };
}

/** Follows the agents of a chat while the caller lives. */
export function openAgents(chat: ChatRef): Agents {
  if (Live.fixtures()) return fixtureAgents(chat);
  const feed = new AgentsFeed(chat.server, chat.thread);
  const summary = followInstance({ now: () => feed.summary(), onChange: (listener) => feed.onSummary(listener), dispose: () => feed.dispose() });
  return {
    rows: liveList(feed),
    summary,
    ...complete(() => summary().incomplete, () => feed.complete()),
    toggle: (key, open) => feed.toggle(key, open),
    stop: (key) => feed.stop(key),
  };
}

/** Follows who works for a chat while the caller lives. */
export function openAtWork(chat: ChatRef): AtWork {
  if (Live.fixtures()) return fixtureAtWork(chat);
  const feed = new AgentsAtWorkFeed(chat.server, chat.thread);
  return { state: followInstance(feed), stop: (key) => feed.stop(key) };
}
