// Stands in for ext/vanish-native/src/computers.rs: what an address answers follows from its name.
export type ComputerPhase = "connecting" | "connected" | "reconnecting" | "failed";
export type Way = "open" | "noNetwork" | "tailscaleOff";
export interface Computer { id: string; label: string; address: string; phase: ComputerPhase; problem?: string | null }
export interface ComputerList { computers: Computer[]; way: Way; stayConnected: boolean }
export type ComputerProblem = "address" | "noNetwork" | "tailscaleOff" | "unknownName" | "notTailscale" | "noServer" | "noAnswer" | "notVanish";
export interface ComputerAnswer { problem?: ComputerProblem | null; name?: string | null; version?: string | null; known?: string | null }

const problems: Record<string, ComputerProblem> = {
  "?": "address", offline: "noNetwork", untailed: "tailscaleOff", nowhere: "unknownName", "example.com": "notTailscale", empty: "noServer", asleep: "noAnswer", router: "notVanish",
};
let list: ComputerList = { computers: [], way: "open", stayConnected: false };
const listeners = new Set<(list: ComputerList) => void>();
const change = (patch: Partial<ComputerList>) => {
  list = { ...list, ...patch };
  for (const listener of listeners) queueMicrotask(() => listener(list));
};
let made = 0;
const address = (host: string, port: string) => (port && port !== "8264" ? `${host}:${port}` : host);

export const Computers = {
  onPhone: () => true,
  usualPort: () => 8264,
  now: () => list,
  onChange(listener: (list: ComputerList) => void) {
    listeners.add(listener);
    return () => void listeners.delete(listener);
  },
  async ask(host: string, _port: string): Promise<ComputerAnswer> {
    const problem = problems[host.trim()];
    if (problem) return { problem };
    return { name: host.trim().toUpperCase(), version: "0.1.0", known: list.computers.find((computer) => computer.address.startsWith(host.trim()))?.id };
  },
  add(host: string, port: string, label: string) {
    const id = `computer-${++made}`;
    change({ computers: [...list.computers, { id, label, address: address(host, port), phase: "connected" }] });
    return id;
  },
  edit(id: string, host: string, port: string, label: string) {
    change({ computers: list.computers.map((computer) => (computer.id === id ? { ...computer, label, address: address(host, port) } : computer)) });
  },
  remove: (id: string) => change({ computers: list.computers.filter((computer) => computer.id !== id) }),
  retry: (id: string) => change({ computers: list.computers.map((computer) => (computer.id === id ? { ...computer, phase: "connecting", problem: null } : computer)) }),
  stayConnected(on: boolean) {
    change({ stayConnected: on });
    return on;
  },
  setNotices(_sound: boolean, _onlyWhenNeeded: boolean) {},
  /** Only here: the state a picture or test starts from. */
  sample: (next: Partial<ComputerList>) => change(next),
};
