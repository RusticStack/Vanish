// What the thread panel shows. Rust works it out; tests and pictures bring invented data.
import { cleanup, effect, signal, untracked, type Accessor } from "nsh";
import { Live, ThreadPanelFeed, type ThreadPanelState } from "vanish-native";
import { chatKey, type ChatRef } from "../../shell/api";
import { fixturePanel } from "./fixture";

export type { LimitTone, PanelContext, PanelLimit, PanelLimits, PanelScript, PanelScriptIcon, ThreadPanelState } from "vanish-native";

/** Gives the state of a chat's panel and follows the chat; null while the chat is not known. */
export type FollowPanel = (chat: Accessor<ChatRef>) => Accessor<ThreadPanelState | null>;

// The pace of a limit changes with the time alone.
const MINUTE = 60_000;

const livePanel: FollowPanel = (chat) => {
  const state = signal<ThreadPanelState | null>(null);
  effect(() => {
    chatKey(chat());
    const { server, thread } = untracked(chat);
    const feed = new ThreadPanelFeed(server, thread);
    state.set(feed.now());
    const stop = feed.onChange(state.set);
    const timer = setInterval(() => feed.refresh(), MINUTE);
    cleanup(() => {
      clearInterval(timer);
      stop();
      feed.dispose();
    });
  });
  return state;
};

export const followPanel: FollowPanel = (chat) => (Live.fixtures() ? fixturePanel(chat) : livePanel(chat));
