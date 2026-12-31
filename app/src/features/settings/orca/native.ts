// What the server of this computer finds of Orca, or of Claude Code and Codex when there is no Orca,
// in the shapes of data.ts. SSH servers go into the app's own list of computers; the server takes
// everything else.
import { signal, untracked } from "nsh";
import { Machines, Orca, OrcaMove, type OrcaFinding } from "vanish-native";
import type { OrcaChoices, OrcaData, OrcaOutcome, OrcaReport, OrcaScan, OrcaServer } from "./data";

/** How the list of computers writes the same server. */
const addressOf = ({ host, port, user }: OrcaServer) => `${user ? `${user}@` : ""}${host}${port === 22 ? "" : `:${port}`}`;

function scanOf(from: OrcaScan["from"], found: OrcaFinding): OrcaScan {
  const known = new Set(Machines.now().machines.map((machine) => machine.address));
  const servers = found.servers.map(({ configHost, user, ...server }) => ({ ...server, ...(configHost ? { configHost } : {}), ...(user ? { user } : {}) }));
  return {
    from,
    recoverHistory: found.recoverHistory,
    accounts: found.accounts.map(({ organization, ...account }) => ({ ...account, ...(organization ? { organization } : {}) })),
    servers,
    projects: found.projects,
    chats: found.chats.map(({ project, historyOnly, ...chat }) => ({ ...chat, ...(project == null ? {} : { project }), ...(historyOnly == null ? {} : { historyOnly }) })),
    reasons: found.reasons,
    leftOut: found.leftOut,
    warnings: found.warnings,
    present: [...found.present, ...servers.filter((server) => known.has(addressOf(server))).map((server) => server.key)],
    removed: found.removed,
  };
}

const text = (error: unknown) => (error instanceof Error ? error.message : String(error));

async function saveServer(server: OrcaServer, choices: OrcaChoices): Promise<OrcaOutcome> {
  if (choices.items[server.key] === "skip") return { type: "skipped", detail: "Not chosen." };
  try {
    const { added } = await Machines.save(server.configHost ?? "", server.host, server.user ?? "", server.port === 22 ? "" : String(server.port), server.label);
    return { type: added ? "added" : "alreadyThere" };
  } catch (error) {
    return { type: "failed", detail: text(error) };
  }
}

export function nativeOrca(): OrcaData {
  const phase = signal<ReturnType<OrcaData["phase"]>>("unknown");
  const message = signal<string | null>(null);
  const scan = signal<OrcaScan | null>(null);
  const progress = signal<{ done: number; total: number } | null>(null);
  const report = signal<OrcaReport | null>(null);
  let stop: (() => void) | null = null;

  /** Ends when everything has an outcome, or with `stop`. */
  const run = (move: OrcaMove, before: number) =>
    new Promise<void>((done, fail) => {
      let over = false;
      const follow = () => {
        // Called once more on its way, the move may be gone already.
        if (over) return;
        const state = move.now();
        progress.set({ done: before + state.done, total: before + state.total });
        over = state.finished || !!state.failure;
        if (state.failure) fail(new Error(state.failure));
        else if (state.finished) done();
      };
      stop = () => {
        over = true;
        done();
      };
      move.onChange(follow);
      follow();
    });

  return {
    phase,
    message,
    scan,
    progress,
    report,
    look: async () => {
      if (untracked(phase) === "looking") return;
      phase.set("looking");
      report.set(null);
      try {
        const orca = await Orca.scan();
        const own = orca ? null : await Orca.scanPrograms();
        const found = orca ? scanOf("orca", orca) : own && scanOf("programs", own);
        scan.set(found);
        phase.set(found ? "found" : "absent");
      } catch (error) {
        message.set(text(error));
        phase.set("failed");
      }
    },
    move: async (choices) => {
      const found = untracked(scan);
      if (!found || untracked(progress)) return;
      progress.set({ done: 0, total: found.servers.length });
      const items: OrcaReport["items"][number][] = [];
      let stopped = false;
      stop = () => { stopped = true; };
      try {
        for (const server of found.servers) {
          items.push({ kind: "server", key: server.key, outcome: await saveServer(server, choices) });
          progress.set({ done: items.length, total: found.servers.length });
          if (stopped) return;
        }
        const reviewed = [...found.accounts, ...found.projects, ...found.chats].map((item) => item.key);
        const move = new OrcaMove(found.from, { reviewed, items: Object.entries(choices.items).map(([key, choice]) => ({ key, choice })) });
        try {
          await run(move, items.length);
        } finally {
          // Also after a failure, keep the outcomes of items that made it across.
          for (const { kind, key, outcome, detail } of move.items()) items.push({ kind, key, outcome: outcome === "skipped" || outcome === "failed" ? { type: outcome, detail: detail ?? "" } : { type: outcome } });
          move.dispose();
        }
      } finally {
        stop = null;
        report.set({ items });
        progress.set(null);
      }
    },
    stop: () => stop?.(),
  };
}
