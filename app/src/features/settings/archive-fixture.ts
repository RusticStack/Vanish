// Invented archived threads and notices. They answer like the real modules.
import type { ArchivedRow, ArchiveModule, ArchiveView, LicensesModule } from "vanish-native";

const HOUR = 3_600_000;
const wait = (ms: number) => new Promise<void>((done) => setTimeout(done, ms));

export interface ArchiveScenario {
  threads?: { project: string; title: string; archived: number; created: number }[];
  /** This many more in one project. */
  more?: number;
  problems?: string[];
  /** What the server says to every change. */
  fails?: string;
}

const threads = [
  { project: "harbor-api", title: "Split the upload worker from the API", archived: 5.5, created: 30 },
  { project: "harbor-api", title: "Why does the nightly job run twice?", archived: 50, created: 74 },
  { project: "paper-lantern", title: "Draft the landing page", archived: 200, created: 420 },
];

export function fixtureArchive(scenario: ArchiveScenario = {}): ArchiveModule {
  let all = [...(scenario.threads ?? threads), ...Array.from({ length: scenario.more ?? 0 }, (_, index) => ({ project: "orchard", title: `Prune tree ${index + 1}`, archived: 300 + index, created: 900 + index }))].map((thread, index) => ({ ...thread, id: `archived-${index}` }));
  let problems = scenario.problems ?? [];
  const listeners = new Set<() => void>();
  const tell = () => listeners.forEach((listener) => listener());
  const view = (query: string, loading: boolean): ArchiveView => {
    const text = query.trim().toLowerCase();
    const now = Date.now();
    const rows: ArchivedRow[] = [];
    for (const project of new Set(all.map((thread) => thread.project))) {
      const found = all.filter((thread) => thread.project === project && `${project} ${thread.title}`.toLowerCase().includes(text));
      if (found.length === 0) continue;
      const row = { server: "local", place: null, mark: null, picture: null, archivedAt: 0, createdAt: 0, last: false };
      rows.push({ ...row, key: project, thread: null, title: project });
      found.forEach((thread, index) => rows.push({ ...row, key: thread.id, thread: thread.id, title: thread.title, archivedAt: now - thread.archived * HOUR, createdAt: now - thread.created * HOUR, last: index === found.length - 1 }));
    }
    return loading ? { rows: [], total: 0, loading, problems: [] } : { rows, total: all.length, loading, problems };
  };
  const take = async (id: string) => {
    await wait(20);
    if (scenario.fails) throw new Error(scenario.fails);
    all = all.filter((thread) => thread.id !== id);
    tell();
  };
  let asked = false;
  return {
    onChange(_scope, query, listener) {
      const send = () => listener(view(query, !asked));
      listeners.add(send);
      send();
      if (!asked) {
        void wait(20).then(() => {
          asked = true;
          tell();
        });
      }
      return () => {
        listeners.delete(send);
      };
    },
    retry() {
      problems = [];
      tell();
    },
    unarchive: (_server, thread) => take(thread),
    remove: (_server, thread) => take(thread),
  };
}

const notices = [
  { name: "gix", version: "0.80.0", license: "MIT OR Apache-2.0", url: "https://github.com/GitoxideLabs/gitoxide", parts: "Server" },
  { name: "Inter", version: "", license: "OFL-1.1", url: "https://github.com/rsms/inter", parts: "App" },
  { name: "serde", version: "1.0.228", license: "MIT OR Apache-2.0", url: "https://github.com/serde-rs/serde", parts: "App, Server" },
  { name: "tokio", version: "1.48.0", license: "MIT", url: "https://github.com/tokio-rs/tokio", parts: "App, Server" },
];

export const fixtureLicenses = (): LicensesModule => ({
  find(query) {
    const text = query.trim().toLowerCase();
    const rows = notices.map((notice) => ({ ...notice, key: `${notice.name} ${notice.version}` })).filter((row) => `${row.name} ${row.license}`.toLowerCase().includes(text));
    return { rows, total: notices.length };
  },
  text: (key) => `The notice of ${key}.\n\nPermission is hereby granted, free of charge, to any person obtaining a copy of this software.`,
});
