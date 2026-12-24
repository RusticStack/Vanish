// Stand-ins of the base: connections, projects, threads and the server of this computer. The
// screens get their data from `src/fixtures`; these only have to be there.
import type { ConnectionsModule, LiveModule, ProjectsModule, ThreadsModule } from "./types";

interface WatchfulLive extends LiveModule {
  setVisible(visible: boolean): void;
  setFocused(focused: boolean): void;
  setOnline(online: boolean): void;
  woke(): void;
}

export type LocalServerState = "starting" | "running" | "failed";
export interface LocalServerStatus { state: LocalServerState; error?: string | null }
export interface QuitEffects { unknown: boolean; service: boolean; agents: number; schedules: number; workflows: number; watches: number; devices: number }
export interface LocalServerModule {
  now(): LocalServerStatus;
  onChange(listener: (status: LocalServerStatus) => void): () => void;
  keep(): Promise<void>;
  retry(): void;
  stop(): Promise<boolean>;
  quitEffects(): Promise<QuitEffects | null>;
}
export type AlertKind = "finished" | "failed" | "limited" | "approval" | "question" | "cleared";
export interface Alert { server: string; thread: string; title: string; kind: AlertKind; text: string; origin?: string | null }
export interface AlertsModule { listen(listener: (alerts: Alert[]) => void): () => void }
export const Alerts: AlertsModule = { listen: () => () => {} };
interface AllThreads extends ThreadsModule {
  working(): number;
  onWorking(listener: (count: number) => void): () => void;
}

const none = () => () => {};
const nothing = async () => {};
export const Live: WatchfulLive = { fixtures: () => true, start() {}, run: nothing, stop() {}, setVisible() {}, setFocused() {}, setOnline() {}, woke() {} };
export const Connections: ConnectionsModule = { now: () => [], onChange: none, retry() {} };
export const Projects: ProjectsModule = { now: () => [], onChange: none };
export const LocalServer: LocalServerModule = { now: () => ({ state: "running" }), onChange: none, keep: nothing, retry() {}, stop: async () => true, quitEffects: async () => null };
export const Threads: AllThreads = {
  keys: () => [], row: () => null, onChange: none, waiting: () => 0, onWaiting: none, working: () => 0, onWorking: none,
  rename: nothing, setPinned: nothing, setSettled: nothing, markRead() {}, send: nothing, delete: nothing,
};
