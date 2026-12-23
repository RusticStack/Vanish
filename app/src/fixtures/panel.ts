// The thread panel over invented servers, scripts and limits.
import { signal } from "nsh";
import type { Limit, PanelData, Script } from "../features/thread-panel/data";
import { client } from "../shell/client";

const HOUR = 3_600_000;
const limit = (id: string, label: string, left: number, rest: Partial<Limit> = {}): Limit => ({
  id, label, account: null, shown: left, left, tone: left <= 10 ? "error" : left <= 20 ? "warning" : null, tick: null, pace: null, timeLeft: null, resetsAt: null, ...rest,
});

export function fixturePanel(): PanelData {
  const scripts = signal<readonly Script[]>([]);
  let made = 0;
  return {
    panel: (chat) => {
      const thread = client().threads().find((item) => item.server === chat.server && item.id === chat.thread);
      const connection = client().connections().find((item) => item.server === chat.server);
      if (!thread || !connection) return null;
      const project = client().projects().find((item) => item.server === chat.server && item.id === thread.projectId);
      const fiveHours = limit("5h", "5h", 58, { pace: "on", timeLeft: 55, tick: 55, resetsAt: Date.now() + 2.7 * HOUR });
      const weekly = limit("weekly", "Weekly", 17, { pace: "ahead", timeLeft: 41, tick: 41, resetsAt: Date.now() + 69 * HOUR });
      return {
        server: connection.label,
        thisMachine: true,
        trouble: connection.connected ? null : connection.text,
        folder: project?.path ?? null,
        editors: [{ id: "cursor", label: "Cursor" }, { id: "vscode", label: "VS Code" }, { id: "file-manager", label: "Explorer" }],
        noEditors: null,
        scripts: project ? [...scripts()] : [],
        usage: {
          showUsed: false,
          unavailable: null,
          groups: [{ key: "claude", provider: thread.provider, label: thread.provider === "codex" ? "Codex" : "Claude", account: null, accounts: 1, weekly: true, summary: [weekly], more: 0, limits: [fiveHours, weekly] }],
        },
        context: { used: 84_200, max: 200_000, percent: 42, compactAt: 167_000, input: 82_900, cached: 79_400, output: 1_300 },
      };
    },
    openIn: async () => {},
    runScript: async () => {},
    saveScript: async (_chat, script) => {
      const saved = { ...script, id: script.id ?? `script-${++made}` };
      scripts.update((list) => (script.id ? list.map((item) => (item.id === script.id ? saved : item)) : [...list, saved]));
    },
    deleteScript: async (_chat, id) => scripts.update((list) => list.filter((item) => item.id !== id)),
  };
}
