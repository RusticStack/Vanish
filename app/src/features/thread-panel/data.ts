// What the thread panel shows. Rust works it out; tests and pictures bring invented data.
import { cleanup, effect, signal, untracked, type Accessor } from "nsh";
import { DevServers, Live, ThreadPanelFeed, type DevServer, type ThreadPanelState } from "vanish-native";
import { chatKey, type ChatRef } from "../../shell/api";
import { fixturePanel, fixtureServers } from "./fixture";

export type { DevServer, LimitTone, PanelContext, PanelLimit, PanelLimits, PanelScript, PanelScriptIcon, ThreadPanelState } from "vanish-native";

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

/** The servers that run because of a chat, while the caller lives. */
export function followServers(chat: ChatRef): Accessor<DevServer[]> {
  if (Live.fixtures()) return fixtureServers(chat);
  const feed = new DevServers(chat.server, chat.thread);
  const servers = signal(feed.now());
  const stop = feed.onChange(servers.set);
  cleanup(() => {
    stop();
    feed.dispose();
  });
  return servers;
}

export const stopServer = (server: string, target: DevServer) => (Live.fixtures() || target.pid == null ? Promise.resolve() : DevServers.stop(server, target.pid, target.port));
