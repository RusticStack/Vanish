// Invented MCP servers. They answer like the real module: one signs in, one does not answer.
import type { FoundServer, McpDraft, McpModule, McpServerRow, McpState } from "vanish-native";

const wait = (ms: number) => new Promise<void>((done) => setTimeout(done, ms));
const row = (name: string, address: string, more: Partial<McpServerRow> = {}): McpServerRow => ({ name, address, command: !address.startsWith("http"), group: "other", note: null, canSignIn: false, unreachable: false, off: false, eager: address.startsWith("http") ? null : false, ...more });
const agent = (name: string, address: string, from: string, agents: string[], more: Partial<FoundServer> = {}): FoundServer => ({ name, address, command: !address.startsWith("http"), from, files: from, agents, state: "new", eager: null, ...more });

export interface McpScenario {
  state?: Partial<McpState>;
  /** What the server says to every change. */
  fails?: string;
}

const first = (): McpState => ({
  servers: [
    row("linear", "https://mcp.linear.app/mcp", { group: "signedIn" }),
    row("sentry", "https://mcp.sentry.dev/mcp", { group: "needsSignIn", canSignIn: true }),
    row("context7", "https://mcp.context7.com/mcp", { note: { label: "Uses headers", detail: "Uses the headers set here. Every agent gets it.", tone: "ready" } }),
    row("internal-docs", "https://docs.example.test/mcp", { unreachable: true, note: { label: "Unreachable", detail: "Could not reach it to check for a sign-in.", tone: "error" } }),
    row("playwright", "npx @playwright/mcp@latest --headless", { note: { label: "Local", detail: "Runs on this computer.", tone: "ready" } }),
    row("postgres", "npx @modelcontextprotocol/server-postgres", { off: true, note: { label: "Turned off", detail: "Turned off in settings.", tone: "muted" } }),
  ],
  own: [],
  checking: false,
  error: null,
  gatewayOff: null,
  found: [
    agent("figma", "https://mcp.figma.com/mcp", "Claude, Codex", ["claudeAgent", "codex"]),
    agent("filesystem", "npx @modelcontextprotocol/server-filesystem C:\\projects", "Claude · harbor-api", ["claudeAgent"]),
    agent("context7", "https://mcp.context7.com/mcp", "Codex", ["codex"], { state: "added" }),
    agent("old-search", "", "Antigravity", ["antigravity"], { address: null, state: "unsupported" }),
  ],
  foundError: null,
  failures: [],
  approvals: [],
});

export function fixtureMcp(scenario: McpScenario = {}): McpModule {
  const states = new Map<string, McpState>();
  const listeners = new Set<{ server: string; project: string | null; listener: (state: McpState) => void }>();
  const all = (server: string) => {
    if (!states.has(server)) states.set(server, { ...first(), ...scenario.state });
    return states.get(server)!;
  };
  const now = (server: string, project: string | null): McpState => ({ ...all(server), own: project ? all(server).own : [] });
  const put = (server: string, next: Partial<McpState>) => {
    states.set(server, { ...all(server), ...next });
    for (const entry of listeners) if (entry.server === server) entry.listener(now(server, entry.project));
  };
  const work = async () => {
    await wait(20);
    if (scenario.fails) throw new Error(scenario.fails);
  };
  const change = (server: string, name: string, next: Partial<McpServerRow>) => put(server, { servers: all(server).servers!.map((entry) => (entry.name === name ? { ...entry, ...next } : entry)) });
  const drafts = (source: string, address: string, command: boolean): Omit<McpDraft, "origin"> => ({
    source,
    name: source,
    command,
    program: command ? address.split(" ")[0]! : "",
    args: command ? address.split(" ").slice(1).join("\n") : "",
    url: command ? "" : address,
    variables: source === "context7" ? [{ name: "Authorization", value: "", secret: true, saved: "Authorization" }] : [],
    client: null,
    dropped: source === "figma" ? ["timeout"] : [],
  });
  return {
    now,
    onChange(server, project, listener) {
      const entry = { server, project, listener };
      listeners.add(entry);
      return () => {
        listeners.delete(entry);
      };
    },
    async check(server) {
      put(server, { checking: true });
      await wait(20);
      put(server, { checking: false });
    },
    draft(server, origin, source) {
      const found = origin === "agent" ? all(server).found?.find((entry) => entry.name === source) : all(server).servers?.find((entry) => entry.name === source);
      return found ? { origin, ...drafts(source, found.address ?? "", found.command) } : null;
    },
    problem(server, draft) {
      const name = draft.name.trim();
      if (!/^[a-z][a-z0-9_-]*$/.test(name)) return { field: "name", index: 0, text: "Use lowercase letters, digits, - and _, starting with a letter." };
      if (draft.origin !== "saved" && all(server).servers?.some((entry) => entry.name === name)) return { field: "name", index: 0, text: "Vanish already has a server with this name." };
      if (draft.command && !draft.program.trim()) return { field: "program", index: 0, text: "Enter the command that starts the server." };
      if (!draft.command && !/^https?:\/\/\S+$/.test(draft.url.trim())) return { field: "url", index: 0, text: "Enter an http:// or https:// URL." };
      const bare = draft.variables.findIndex((variable) => !variable.name.trim());
      return bare < 0 ? null : { field: "variable", index: bare, text: "Give it a name without spaces." };
    },
    async save(server, draft) {
      await work();
      const address = draft.command ? [draft.program, ...draft.args.split("\n").filter(Boolean)].join(" ") : draft.url;
      const next = row(draft.name.trim(), address, draft.command ? {} : { group: "needsSignIn", canSignIn: true });
      put(server, {
        servers: [...all(server).servers!.filter((entry) => entry.name !== next.name), next],
        found: all(server).found!.map((entry) => (draft.origin === "agent" && entry.name === draft.source ? { ...entry, state: "added" } : entry)),
      });
    },
    async turnOn(server, name, found) {
      await work();
      if (found) put(server, { found: all(server).found!.map((entry) => (entry.name === name ? { ...entry, state: "new" } : entry)) });
      else change(server, name, { off: false, note: null });
    },
    async setEager(server, name, eager) {
      await work();
      change(server, name, { eager });
    },
    async remove(server, project, name, origin) {
      await work();
      if (project && origin === "project") put(server, { own: all(server).own.filter((entry) => entry.name !== name) });
      else if (origin === "agent") put(server, { failures: all(server).failures.filter((entry) => entry.name !== name), found: all(server).found!.map((entry) => (entry.name === name ? { ...entry, state: "off" } : entry)) });
      else put(server, { servers: all(server).servers!.filter((entry) => entry.name !== name) });
    },
    async signIn() {
      await work();
      return "https://example.test/authorize";
    },
    async finishSignIn(server, _project, name, chat, address) {
      await wait(20);
      if (!address.includes("code=")) throw new Error("That address holds no answer of the sign-in page. Copy the whole address.");
      if (chat) put(server, { failures: all(server).failures.filter((entry) => entry.name !== name) });
      else change(server, name, { group: "signedIn", canSignIn: false });
    },
    async signOut(server, _project, name) {
      await work();
      change(server, name, { group: "needsSignIn", canSignIn: true });
    },
    async revoke(server, approvals) {
      await work();
      put(server, { approvals: all(server).approvals.filter((entry) => !approvals.includes(entry.key)) });
    },
  };
}
