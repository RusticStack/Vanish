// Invented measurements and logs.
import type { ServerDiagnosticsModule, ExportAddress, LogReport, ProcessRow, ProcessView, UseHistory } from "vanish-native";

const MB = 1024 * 1024;
const MINUTE = 60_000;
const wait = (ms: number) => new Promise<void>((done) => setTimeout(done, ms));

export interface DiagnosticsScenario {
  /** This many more processes below an agent. */
  processes?: number;
  fails?: string;
  quiet?: boolean;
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

const report = (quiet: boolean): LogReport => {
  const now = Date.now();
  const trace = "8f1c2d7e90ab45c6b1d2e3f405162738";
  if (quiet) return { at: now, spans: 18_204, failed: 0, slow: 0, slowFrom: 5000, unreadable: 0, note: null, failures: [], common: [], slowest: [], lines: [], names: [] };
  return {
    at: now, spans: 18_204, failed: 14, slow: 6, slowFrom: 5000, unreadable: 0, note: null,
    failures: [
      { name: "git.fetch", cause: "ssh: connect to host example.test port 22: Connection timed out. fatal: Could not read from remote repository. Please make sure you have the correct access rights and the repository exists.", ms: 21_400, at: now - 6 * MINUTE },
      { name: "provider.models", cause: "The program ended before it answered.", ms: 812, at: now - 190 * MINUTE },
    ],
    common: [{ name: "git.fetch", cause: "ssh: connect to host example.test port 22: Connection timed out", count: 12, at: now - 6 * MINUTE }],
    slowest: [{ name: "worktree.create", ms: 48_200, at: now - 42 * MINUTE, trace }, { name: "git.fetch", ms: 21_400, at: now - 6 * MINUTE, trace }],
    lines: [{ level: "Warning", span: "git.fetch", text: "The fetch of origin was given up after 20 s. It is tried again in 5 min.", at: now - 6 * MINUTE, trace }, { level: "Error", span: "provider.models", text: "claude ended with code 1 before it answered", at: now - 190 * MINUTE, trace }],
    names: [{ name: "db.query", count: 15_020, failures: 0, average: 0.4, longest: 61 }, { name: "git.status", count: 1210, failures: 0, average: 38, longest: 940 }],
  };
};

export function fixtureDiagnostics(scenario: DiagnosticsScenario = {}): ServerDiagnosticsModule {
  let rows = base();
  for (let index = 0; index < (scenario.processes ?? 0); index += 1) rows.splice(3, 0, process(20_000 + index, 2, `worker-${index}.exe`, "Below an agent", index % 7, 20 + (index % 90)));
  const listeners = new Set<(view: ProcessView | null) => void>();
  let exports: ExportAddress[] = [
    { signal: "traces", saved: "", running: "", fixedBy: null },
    { signal: "metrics", saved: "", running: "", fixedBy: null },
    { signal: "logs", saved: "", running: "http://localhost:4318/v1/logs", fixedBy: "OTEL_EXPORTER_OTLP_LOGS_ENDPOINT" },
  ];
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
    async logs() {
      await work();
      return report(scenario.quiet ?? false);
    },
    openLogs: work,
    async exports() {
      await wait(20);
      return exports;
    },
    async checkExport(_server, _signal, address) {
      await wait(20);
      return address.includes("localhost") ? { ok: true, text: "Connected in 4 ms" } : { ok: false, text: "Unreachable" };
    },
    async saveExports(_server, addresses) {
      await work();
      exports = exports.map((entry) => ({ ...entry, saved: addresses[entry.signal] }));
    },
  };
}
