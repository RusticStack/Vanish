// What the thread panel shows. Rust works it out; tests and pictures bring invented data.
import { cleanup, computed, effect, lifecycle, untracked, type Accessor } from "nsh";
import { DevServers, Live, MachineLoad, ThreadPanelFeed, ThreadUsage, type DevServer, type LoadRow, type ThreadPanelState, type ThreadUsed } from "vanish-native";
import { chatKey, type ChatRef } from "../../shell/api";
import { followInstance, instanceState } from "../../shell/instance";
import { fixtureLoad, fixturePanel, fixtureServers, fixtureUsed } from "./fixture";

export type { DevServer, LimitTone, LoadRow, PanelContext, PanelLimit, PanelLimits, PanelPullRequest, PanelScript, PanelTask, ThreadPanelState, ThreadUsed } from "vanish-native";

/** A chat, or without one a new chat of the project. */
export interface Beside {
  chat: ChatRef | null;
  server: string;
  projectId: string | null;
}

/** Gives the state of the panel and follows what it stands beside; null while that is not known. */
export type FollowPanel = (beside: Beside) => Accessor<ThreadPanelState | null>;

const besideKey = ({ chat, server, projectId }: Beside) => (chat ? chatKey(chat) : `${server}/new/${projectId}`);

// The pace of a limit changes with the time alone.
const MINUTE = 60_000;

const livePanel: FollowPanel = (beside) => {
  const key = computed(() => besideKey(beside));
  const feed = computed(() => {
    key();
    return untracked(() => {
      const rust = new ThreadPanelFeed(beside.server, beside.chat?.thread, beside.projectId);
      return { rust, ...instanceState(rust, () => rust.now()) };
    });
  });
  effect(() => cleanup(feed().end));
  effect(() => {
    const { rust } = feed();
    if (lifecycle() === "background") return;
    const timer = setInterval(() => rust.refresh(), MINUTE);
    cleanup(() => clearInterval(timer));
  });
  return () => feed().state();
};

export const followPanel: FollowPanel = (beside) => (Live.fixtures() ? fixturePanel(beside) : livePanel(beside));

/** The servers that run because of a chat, while the caller lives. */
export function followServers(chat: ChatRef): Accessor<DevServer[]> {
  return Live.fixtures() ? fixtureServers(chat) : followInstance(new DevServers(chat.server, chat.thread));
}

/** What a chat has used since it began, while the caller lives. Its server is asked when a turn ends. */
export function followUsed(chat: ChatRef): Accessor<ThreadUsed> {
  return Live.fixtures() ? fixtureUsed(chat) : followInstance(new ThreadUsage(chat.server, chat.thread));
}

export const stopServer = (server: string, target: DevServer) => (Live.fixtures() || target.pid == null ? Promise.resolve() : DevServers.stop(server, target.pid, target.port));

/** The address of a server on another computer for a browser of this one: its port opens here too. */
export const openHere = (server: string, target: DevServer) => (Live.fixtures() ? Promise.resolve(target.url) : DevServers.openHere(server, target.url));

export const closeHere = (server: string, port: number) => {
  if (!Live.fixtures()) DevServers.closeHere(server, port);
};

const MEASURE_EVERY = 15_000;

/** The load of a server's computer, measured while the caller lives and the app is in view. */
export function followLoad(server: string): Accessor<LoadRow[]> {
  if (Live.fixtures()) return fixtureLoad();
  const load = new MachineLoad(server);
  const rows = followInstance(load);
  effect(() => {
    if (lifecycle() === "background") return;
    load.measure();
    const timer = setInterval(() => load.measure(), MEASURE_EVERY);
    cleanup(() => clearInterval(timer));
  });
  return rows;
}
