// Stand-ins of the base: connections, projects, threads and the server of this computer. The
// screens get their data from `src/fixtures`; these only have to be there.
import type { ConnectionsModule, LiveModule, ProjectsModule, ThreadsModule } from "./types";

export type LocalServerState = "starting" | "running" | "failed";
export interface LocalServerStatus { state: LocalServerState; error?: string | null }
export interface LocalServerModule {
  now(): LocalServerStatus;
  onChange(listener: (status: LocalServerStatus) => void): () => void;
  keep(): Promise<void>;
  retry(): void;
  stop(): Promise<boolean>;
}
interface AllThreads extends ThreadsModule {
  working(): number;
  onWorking(listener: (count: number) => void): () => void;
}

const none = () => () => {};
const nothing = async () => {};
export const Live: LiveModule = { fixtures: () => true, start() {}, run: nothing, stop() {} };
export const Connections: ConnectionsModule = { now: () => [], onChange: none, retry() {} };
export const Projects: ProjectsModule = { now: () => [], onChange: none };
export const LocalServer: LocalServerModule = { now: () => ({ state: "running" }), onChange: none, keep: nothing, retry() {}, stop: async () => true };
export const Threads: AllThreads = {
  keys: () => [], row: () => null, onChange: none, waiting: () => 0, onWaiting: none, working: () => 0, onWorking: none,
  rename: nothing, setPinned: nothing, setSettled: nothing, markRead() {}, send: nothing, delete: nothing,
};
