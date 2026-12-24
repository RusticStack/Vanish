// Stand-in for the Rust module, only for quick looks at the screens: one file per area.
export * from "./chat";
export * from "./composer";
export * from "./device";
export * from "./git";
export * from "./files";
export * from "./native";
export * from "./phone";
export * from "./preview";
export * from "./settings";
export * from "./accounts";
export * from "./sidebar";
export * from "./snapshots";
export * from "./terminal";
export * from "./types";
export * from "./usage";
export * from "./workflows";
import type { DiagnosticsModule } from "./types";

export const Diagnostics = { start: () => ({ uncleanEnd: false }), openLog() {}, ended() {}, recent: async () => () => ({ lines: [] }), note() {} } as DiagnosticsModule;
