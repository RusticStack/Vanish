// Invented computers and servers, for tests and pictures.
// Nothing here reads the ssh config, starts ssh or asks Tailscale.
import { signal, untracked } from "nsh";
import type { ConnectionsData, DiscoveredHost, LoadBalancing, Machine, Probe, SshPrompt, SshTarget, TailscaleState } from "./data";

export type ConnectionsScenario = "content" | "failed" | "no-tailscale" | "worker" | "replacement";

const STEP = 60;
const wait = (ms: number) => new Promise<void>((done) => setTimeout(done, ms));
const VERSION = "0.1.0";

const machine = (id: string, kind: Machine["kind"], label: string, address: string, rest: Partial<Machine> = {}): Machine => ({
  id, kind, label, address,
  enabled: true, pinned: false, phase: "connected", activity: null, attempt: 0, retryAt: null,
  diagnosis: null, version: VERSION, updateAvailable: false, managed: kind === "ssh" || kind === "wsl", hint: null, icon: null, seenAs: null, ...rest,
});

const local = machine("local", "local", "This computer", "DESK");

function invented(now: number): Machine[] {
  return [
    local,
    machine("ubuntu", "wsl", "Ubuntu", "Ubuntu", { enabled: false, phase: "off", version: null }),
    machine("laptop", "tailscale", "Harbor laptop", "harbor-laptop", { seenAs: "laptop" }),
    machine("attic", "tailscale", "attic-server", "attic-server", { phase: "offline", version: null, enabled: false }),
    machine("tablet", "tailscale", "living-room-pc", "living-room-pc", { phase: "off", enabled: false, version: null, hint: "Vanish does not run there. Start it on that computer." }),
    machine("build", "ssh", "build", "ada@build.harbor.example:2222", { pinned: true, seenAs: "cloud", version: "0.0.9", updateAvailable: true }),
    machine("gpu", "ssh", "gpu-box", "ada@gpu.lantern.example", {
      phase: "reconnecting", attempt: 3, retryAt: now + 14_000,
      diagnosis: {
        headline: "gpu-box does not answer.",
        hops: [
          { label: "This computer is online", result: "ok" },
          { label: "gpu.lantern.example answers on port 22", result: "failed" },
          { label: "ssh signs in", result: "unchecked" },
          { label: "Vanish runs there", result: "unchecked" },
        ],
        steps: ["Check that the server is switched on.", "Check the address: ssh ada@gpu.lantern.example in a terminal should connect.", "If it is only reachable through a VPN, connect the VPN."],
        facts: [
          { label: "Address", value: "ada@gpu.lantern.example:22" },
          { label: "ssh said", value: "connect to host gpu.lantern.example port 22: Connection timed out" },
        ],
      },
    }),
  ];
}

const known: DiscoveredHost[] = [
  { alias: "build", hostname: "build.harbor.example", username: "ada", port: 2222, source: "ssh-config" },
  { alias: "gpu-box", hostname: "gpu.lantern.example", username: "ada", port: null, source: "ssh-config" },
  { alias: "orchard-prod", hostname: "10.0.4.17", username: "deploy", port: null, source: "ssh-config" },
  { alias: "orchard-staging", hostname: "10.0.4.18", username: "deploy", port: null, source: "ssh-config" },
  { alias: "pi.lantern.example", hostname: "pi.lantern.example", username: null, port: 2200, source: "known-hosts" },
];

const addressOf = (target: SshTarget) => {
  const host = known.find((item) => item.alias === target.host);
  const user = target.username || host?.username;
  const port = target.port || (host?.port ? String(host.port) : "");
  const name = host?.hostname ?? target.host;
  return `${user ? `${user}@` : ""}${name}${port && port !== "22" ? `:${port}` : ""}`;
};

export function fixtureConnections(scenario: ConnectionsScenario = "content"): ConnectionsData {
  const phase = signal<"loading" | "ready" | "failed">(scenario === "failed" ? "failed" : "ready");
  const machines = signal<readonly Machine[]>(
    scenario === "no-tailscale" ? invented(Date.now()).filter((item) => item.kind !== "tailscale") : phase() === "ready" ? invented(Date.now()) : [],
  );
  if (scenario === "replacement") {
    const diagnosis = { headline: "A different Vanish server answered.", hops: [], steps: [], facts: [] };
    machines.set([
      { ...local, phase: "failed", diagnosis, replacement: "replacement-id" },
      machine("laptop", "tailscale", "Harbor laptop", "harbor-laptop", { phase: "failed", diagnosis }),
    ]);
  }
  if (scenario === "worker") {
    machines.set([local, machine("build", "ssh", "build", "ada@build.harbor.example:2222", {
      hint: "Connected. Claude setup failed. Choose Try now in the menu to retry.",
    })]);
  }
  const tailscale = signal<TailscaleState>(scenario === "no-tailscale" ? { phase: "missing", name: null } : { phase: "on", name: "desk" });
  const loadBalancing = signal<LoadBalancing>({ enabled: false, weights: {} });
  const prompts = signal<readonly SshPrompt[]>([]);
  const waiting = new Map<string, (text: string | null) => void>();
  let serial = 0;
  let failing = scenario === "failed";
  let probing = 0;
  const patch = (id: string, change: Partial<Machine>) => machines.update((list) => list.map((item) => (item.id === id ? { ...item, ...change } : item)));
  const get = (id: string) => untracked(machines).find((item) => item.id === id);
  const ask = (destination: string, prompt: string, attempt: number) =>
    new Promise<string | null>((done) => {
      const id = `prompt-${++serial}`;
      waiting.set(id, done);
      prompts.update((list) => [...list, { id, destination, prompt, masked: true, attempt }]);
    });
  const settle = (id: string, text: string | null) => {
    prompts.update((list) => list.filter((item) => item.id !== id));
    waiting.get(id)?.(text);
    waiting.delete(id);
  };
  const connect = async (id: string, activities: readonly string[]) => {
    for (const activity of activities) {
      patch(id, { phase: "connecting", activity, diagnosis: null, attempt: 0, retryAt: null });
      await wait(2 * STEP);
      if (!get(id)?.enabled) return;
    }
    patch(id, { phase: "connected", activity: null, version: VERSION, updateAvailable: false });
  };

  return {
    phase,
    message: () => (phase() === "failed" ? "The list of computers could not be read." : null),
    machines,
    tailscale,
    mcpUrl: () => "http://127.0.0.1:4711/mcp",
    loadBalancing,
    prompts,

    refresh: async () => {
      await wait(4 * STEP);
      if (failing) {
        failing = false;
        throw new Error("The list of computers could not be read.");
      }
      if (untracked(phase) !== "ready") machines.set(invented(Date.now()));
      phase.set("ready");
    },
    hosts: async () => {
      await wait(STEP);
      return known;
    },
    probe: async (target) => {
      const mine = ++probing;
      await wait(2 * STEP);
      const address = addressOf(target);
      if (target.host === "stranger") throw new Error("This server's key is not known yet. Connect once with ssh in a terminal, check the key and accept it, then try again.");
      if (target.host === "orchard-prod") {
        // ssh itself asks three times.
        for (let attempt = 1; ; attempt += 1) {
          const text = await ask(address, `${address}'s password:`, attempt);
          if (text === null || mine !== probing) throw new Error("The sign-in was cancelled.");
          await wait(STEP);
          if (text !== "wrong") break;
          if (attempt === 3) throw new Error("The server refused the sign-in. Check the user name and the password.");
        }
      }
      if (mine !== probing) throw new Error("Cancelled.");
      const same = untracked(machines).find((item) => item.kind === "ssh" && item.address === address);
      return { address, platform: "Ubuntu 24.04, x64", installed: target.host === "orchard-staging" ? "0.0.9" : null, running: false, sameAs: same?.label ?? null } satisfies Probe;
    },
    cancelProbe: () => {
      probing += 1;
      for (const id of [...waiting.keys()]) settle(id, null);
    },
    addSsh: async (target, label) => {
      const id = `ssh-${++serial}`;
      machines.update((list) => [...list, machine(id, "ssh", label, addressOf(target), { phase: "connecting", activity: "Signing in…", version: null })]);
      void connect(id, ["Copying Vanish to the server…", "Starting Vanish there…", "Connecting…"]);
      return id;
    },
    setEnabled: async (id, enabled) => {
      patch(id, { enabled, ...(enabled ? {} : { phase: "off", activity: null, diagnosis: null }) });
      if (enabled) void connect(id, get(id)?.kind === "wsl" ? ["Starting Vanish there…"] : ["Connecting…"]);
    },
    setPinned: async (id, pinned) => patch(id, { pinned }),
    selectLocalServer: async (id) => {
      if (id !== get(local.id)?.replacement) throw new Error("The server changed.");
    },
    rename: async (id, label) => (id === local.id ? patch(id, { address: label || local.address }) : patch(id, { label })),
    setIcon: async (id, icon) => patch(id, { icon }),
    retry: async (id) => {
      if (get(id)?.phase === "connected") {
        patch(id, { hint: null });
        return;
      }
      patch(id, { retryAt: null });
      await connect(id, ["Connecting…"]);
    },
    update: async (id) => connect(id, [`Copying Vanish ${VERSION} to the server…`, "Starting it again…"]),
    stop: async (id) => patch(id, { enabled: false, phase: "off", activity: null, diagnosis: null }),
    remove: async (id) => {
      await wait(STEP);
      // A distribution is still on this computer.
      if (get(id)?.kind === "wsl") patch(id, { enabled: false, phase: "off", activity: null, diagnosis: null, version: null });
      else machines.update((list) => list.filter((item) => item.id !== id));
    },
    setLoadBalancing: async (change) => loadBalancing.update((value) => ({ ...value, ...change })),
    answer: (id, text) => settle(id, text),
    cancel: (id) => settle(id, null),
  };
}
