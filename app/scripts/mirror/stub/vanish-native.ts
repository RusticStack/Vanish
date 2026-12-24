// Stand-in for the Rust module, only for quick looks at the screens.
export * from "./chat";
export * from "./types";
export * from "./sidebar";
import type { ConnectionsModule, FontsModule, DiagnosticsModule, LiveModule, ProjectsModule, SampleServer, ServerSettingsModule, Setting, SettingsScope, ThreadsModule } from "./types";
import { defaults } from "./defaults";
export * from "./files";
export * from "./settings";
import type { ConnectionsModule, DiagnosticsModule, LiveModule, ProjectsModule, ThreadsModule } from "./types";

const none = () => () => {};
export const Live: LiveModule = { fixtures: () => true, start() {}, run: async () => {}, stop() {} };
export const Connections: ConnectionsModule = { now: () => [], onChange: none, retry() {} };
export const Projects: ProjectsModule = { now: () => [], onChange: none };
export const Diagnostics = { start: () => ({ uncleanEnd: false }), openLog() {}, ended() {}, recent: async () => () => ({ lines: [] }), note() {} } as DiagnosticsModule;
export const Threads = { keys: () => [], row: () => null, onChange: none, waiting: () => 0, onWaiting: none } as unknown as ThreadsModule;
