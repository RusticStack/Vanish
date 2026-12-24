// The computers this app works with: this one, the owner's others over Tailscale, and servers over
// SSH. Shapes follow vanish-ssh (TunnelState, DiscoveredHost, Probe, PasswordPrompt) and the
// client's connection state. Times are epoch milliseconds.

/** "wsl" is a distribution on this computer. */
export type MachineKind = "local" | "tailscale" | "ssh" | "wsl";

/** What a computer is shown as. The names are the server's. */
export type MachineIcon = "server" | "cloud" | "linux" | "desktop" | "laptop" | "mac-mini" | "mac-studio";

/** What went wrong on the way, in the order it was tried. */
export interface Diagnosis {
  headline: string;
  hops: readonly { label: string; result: "ok" | "failed" | "unchecked" }[];
  steps: readonly string[];
  facts: readonly { label: string; value: string }[];
}

export interface Machine {
  id: string;
  kind: MachineKind;
  label: string;
  os: "windows" | "linux" | "android" | "unknown";
  /** "ada@build.harbor.example:2222", the Tailscale name, or the name this computer has on other devices. */
  address: string;
  enabled: boolean;
  pinned: boolean;
  phase: "off" | "connecting" | "connected" | "reconnecting" | "failed" | "offline";
  /** What is being done right now: "Copying Vanish to the server…". */
  activity: string | null;
  attempt: number;
  retryAt: number | null;
  diagnosis: Diagnosis | null;
  version: string | null;
  /** Older than this app, and Vanish can put the new one there. */
  updateAvailable: boolean;
  /** Vanish installed and started the server there, so it can stop and remove it. */
  managed: boolean;
  /** For computers where Vanish was not found: what to do there. */
  hint: string | null;
  /** What the owner chose. Kept by the computer itself, so every device shows the same. */
  icon: MachineIcon | null;
  /** What its server takes it for; null while it cannot say. */
  seenAs: MachineIcon | null;
}

/** A name from ~/.ssh/config or known_hosts. */
export interface DiscoveredHost {
  alias: string;
  hostname: string;
  username: string | null;
  port: number | null;
  source: "ssh-config" | "known-hosts";
}

export interface SshTarget {
  host: string;
  username: string;
  port: string;
}

/** What is on a server, looked at without changing anything there. */
export interface Probe {
  address: string;
  platform: string;
  /** The Vanish version installed there, if any. */
  installed: string | null;
  running: boolean;
  /** The other machine already in the list that this one is. */
  sameAs: string | null;
}

/** A question of the ssh program itself. The answer goes to ssh and is not kept. */
export interface SshPrompt {
  id: string;
  destination: string;
  prompt: string;
  /** False for a question whose answer may be read, such as a one-time code. */
  masked: boolean;
  /** 2 or more: ssh did not take the answer before. */
  attempt: number;
}

export interface TailscaleState {
  /** "unknown" until it answered for the first time. */
  phase: "unknown" | "on" | "off" | "missing";
  /** This computer's name in the tailnet. */
  name: string | null;
}

export interface LoadBalancing {
  enabled: boolean;
  /** 100 prefer, 50 normal, 25 less often, 0 manual only; a machine not named is 50. */
  weights: Readonly<Record<string, number>>;
}

export interface ConnectionsData {
  phase(): "loading" | "ready" | "failed";
  message(): string | null;
  machines(): readonly Machine[];
  tailscale(): TailscaleState;
  /** The address agents and other programs on this computer use for Vanish's tools. */
  mcpUrl(): string | null;
  loadBalancing(): LoadBalancing;
  prompts(): readonly SshPrompt[];

  /** Commands reject with an Error whose message can be shown as it is. */
  refresh(): Promise<void>;
  hosts(): Promise<readonly DiscoveredHost[]>;
  /** Signs in over ssh and looks, without changing anything there. */
  probe(target: SshTarget): Promise<Probe>;
  /** Installs Vanish there if needed, starts it and connects. Resolves once the machine is in the list. */
  addSsh(target: SshTarget, label: string): Promise<string>;
  cancelProbe(): void;
  setEnabled(id: string, enabled: boolean): Promise<void>;
  setPinned(id: string, pinned: boolean): Promise<void>;
  /** For this computer the name is kept by its server, for all devices; for others only here. Empty: its own name. */
  rename(id: string, label: string): Promise<void>;
  /** Null: as the computer sees itself. */
  setIcon(id: string, icon: MachineIcon | null): Promise<void>;
  retry(id: string): Promise<void>;
  update(id: string): Promise<void>;
  /** Stops the server there, and the agents it runs. */
  stop(id: string): Promise<void>;
  /** Takes it from the list; with `uninstall` also removes the installed server. Projects and chats stay there. */
  remove(id: string, uninstall: boolean): Promise<void>;
  setLoadBalancing(change: Partial<LoadBalancing>): Promise<void>;
  answer(prompt: string, text: string): void;
  cancel(prompt: string): void;
}
