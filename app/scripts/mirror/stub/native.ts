// Stand-ins of the base: connections, projects, threads and the server of this computer. The
// screens get their data from `src/fixtures`; these only have to be there.
import { host, Storage } from "nsh";
import type { ConnectionsModule, LiveModule, ProjectsModule, ThreadsModule } from "./types";

interface WatchfulLive extends LiveModule {
  inSample(): boolean;
  toggleSample(): Promise<void>;
  onBusy(listener: (message: string) => void): () => void;
  setVisible(visible: boolean): void;
  setFocused(focused: boolean): void;
  used(): void;
  setOnline(online: boolean): void;
  woke(): void;
}

type LocalServerState = "starting" | "running" | "failed";
export interface LocalServerStatus { state: LocalServerState; error?: string | null }
export interface QuitEffects { server: string; distribution?: string | null; unknown: boolean; service: boolean; agents: number; schedules: number; workflows: number; watches: number; devices: number }
interface LocalServerModule {
  key(): string;
  select(environmentId: string): Promise<void>;
  now(): LocalServerStatus;
  onChange(listener: (status: LocalServerStatus) => void): () => void;
  keep(): Promise<void>;
  retry(): void;
  makeWay(): Promise<boolean>;
  stop(): Promise<boolean>;
  quitEffects(): Promise<QuitEffects[]>;
}
type AlertKind = "finished" | "failed" | "limited" | "approval" | "question" | "cleared";
export interface Alert { server: string; thread: string; title: string; kind: AlertKind; origin?: string | null }
interface AlertsModule { listen(listener: (alerts: Alert[]) => void): () => void }
export const Alerts: AlertsModule = { listen: () => () => {} };
export const Updates = { prepare: (_id: string, _version: string) => false };
interface AllThreads extends ThreadsModule {
  working(): number;
  onWorking(listener: (count: number) => void): () => void;
}

const none = () => () => {};
const nothing = async () => {};
export const Live: WatchfulLive = {
  inSample: () => host.params.sample === true,
  async toggleSample() { await Storage.setItem("fixture.sample", Live.inSample() ? "exit" : "open"); },
  fixtures: () => true, start() {}, run: nothing, stop() {}, onBusy: none, setVisible() {}, setFocused() {}, used() {}, setOnline() {}, woke() {},
};
export const Connections: ConnectionsModule = { now: () => [], onChange: none, retry() {}, update: nothing };
export const Projects: ProjectsModule = { now: () => [], onChange: none };
export const LocalServer: LocalServerModule = { key: () => "local", select: nothing, now: () => ({ state: "running" }), onChange: none, keep: nothing, retry() {}, makeWay: async () => true, stop: async () => true, quitEffects: async () => [] };
export const Threads: AllThreads = {
  keys: () => [], row: () => null, onChange: none, waiting: () => 0, onWaiting: none, working: () => 0, onWorking: none,
  rename: nothing, markRead() {}, delete: nothing,
};

interface LinkPlace { server: string; id: string }
export interface LinkText { text: string; hidden: number }
interface LinkModel { instance: string; model: string; exact: boolean }
export interface OpenedLink {
  prompt?: string | null;
  hidden: number;
  repository?: string | null;
  repositoryUrl?: string | null;
  pullRequest?: number | null;
  pullRequestUrl?: string | null;
  project?: LinkPlace | null;
  chat?: LinkPlace | null;
  provider?: string | null;
  model?: string | null;
}
interface PromptLinksModule {
  read(query: string): OpenedLink;
  readPrompt(query: string): LinkText | null;
  model(server: string, provider: string, model: string | null): LinkModel | null;
  write(text: string): string | null;
  writeWith(text: string, server: string, project: string | null, instance: string | null, model: string | null): string | null;
}
const inLink = (query: string, wanted: string) => {
  const found = query.split("&").find((pair) => pair.startsWith(`${wanted}=`));
  return found === undefined ? null : decodeURIComponent(found.slice(wanted.length + 1).replaceAll("+", " ")).trim() || null;
};
export const PromptLinks: PromptLinksModule = {
  read(query) {
    const prompt = inLink(query, "prompt");
    if (!prompt) throw new Error("The link has no prompt.");
    const repository = inLink(query, "repo");
    return { prompt, hidden: 0, repository, repositoryUrl: repository && `https://github.com/${repository}`, provider: inLink(query, "provider"), model: inLink(query, "model") };
  },
  readPrompt(query) {
    const text = inLink(query, "prompt");
    return text ? { text, hidden: 0 } : null;
  },
  model: () => null,
  write: (text) => `vanish://new?prompt=${encodeURIComponent(text)}`,
  writeWith: (text) => `vanish://new?prompt=${encodeURIComponent(text)}`,
};
