// Invented measurements.
import type { ProcessRow, ProcessView, ServerDiagnosticsModule, UseHistory } from "vanish-native";

const MB = 1024 * 1024;
const MINUTE = 60_000;
const wait = (ms: number) => new Promise<void>((done) => setTimeout(done, ms));

export interface DiagnosticsScenario {
  /** This many more processes below an agent. */
  processes?: number;
  fails?: string;
}

const process = (pid: number, depth: number, name: string, kind: string, cpu: number, memory: number, children = false): ProcessRow => ({
  key: `${pid}@1`, pid, depth, name, kind, command: `C:\\Program Files\\${name} --stdio`, cpu, memory: memory * MB, read: cpu * 9000, write: cpu * 2100, cpuSeconds: cpu * 31, children, canStop: depth > 0,
});

const base = (): ProcessRow[] => [
  process(4120, 0, "vanish-server.exe", "Server", 1.4, 62, true),
  process(5216, 1, "claude.exe", "Agent", 12.8, 344, true),
  process(5530, 2, "node.exe", "Below an agent", 3.1, 118),
  process(6044, 1, "codex.exe", "Agent", 0.6, 91),
  process(7712, 1, "pwsh.exe", "Terminal", 0, 74, true),
  process(7760, 2, "cargo.exe", "Below a terminal", 188.2, 812),
];

const sum = (rows: ProcessRow[], error: string | null = null): ProcessView => ({
  cpu: rows.reduce((all, row) => all + row.cpu, 0), memory: rows.reduce((all, row) => all + row.memory, 0), read: rows.reduce((all, row) => all + row.read, 0), write: rows.reduce((all, row) => all + row.write, 0),
  serverPid: 4120, at: Date.now(), error, rows,
});

export function fixtureDiagnostics(scenario: DiagnosticsScenario = {}): ServerDiagnosticsModule {
  let rows = base();
  for (let index = 0; index < (scenario.processes ?? 0); index += 1) rows.splice(3, 0, process(20_000 + index, 2, `worker-${index}.exe`, "Below an agent", index % 7, 20 + (index % 90)));
  const listeners = new Set<(view: ProcessView | null) => void>();
  const work = async () => {
    await wait(20);
    if (scenario.fails) throw new Error(scenario.fails);
  };
  return {
    now: () => sum(rows),
    onChange(_server, listener) {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
    async stop(_server, key) {
      await work();
      rows = rows.filter((row) => row.key !== key);
      for (const listener of listeners) listener(sum(rows));
      return null;
    },
    async history(_server, minutes): Promise<UseHistory> {
      await work();
      const now = Date.now();
      return {
        at: now,
        error: null,
        buckets: Array.from({ length: 30 }, (_, index) => {
          const cpu = 18 + 14 * Math.sin(index / 3) + (index === 21 ? 70 : 0);
          return { at: now - (30 - index) * (minutes / 30) * MINUTE, cpu, peak: cpu * 1.6, memory: 900 * MB, read: (index % 5) * 2 * MB, write: (index % 4) * MB };
        }),
        rows: rows.slice(0, 6).map((row) => ({ key: row.key, pid: row.pid, name: row.name, command: row.command, kind: row.kind, cpuSeconds: row.cpuSeconds, peakCpu: row.cpu * 1.4, peakMemory: row.memory * 1.1, read: row.read * 300, write: row.write * 300 })),
      };
    },
    openLogs: work,
  };
}