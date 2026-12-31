// Stands in for ext/vanish-native/src/computers.rs: what an address answers follows from its name.
type ComputerPhase = "connecting" | "connected" | "reconnecting" | "failed";
type Way = "open" | "noNetwork" | "tailscaleOff";
export interface Computer { id: string; label: string; address: string; phase: ComputerPhase; problem?: string | null }
interface ComputerList { computers: Computer[]; way: Way; stayConnected: boolean }
export interface ComputerSearch { way: Way; looking: boolean; found: { name: string; host: string; port: string; environmentId: string }[] }
export type ComputerProblem = "address" | "noNetwork" | "tailscaleOff" | "unknownName" | "notTailscale" | "noServer" | "noAnswer" | "notVanish" | "otherName" | "notLetIn";
interface ComputerAnswer { problem?: ComputerProblem | null; said?: string | null; name?: string | null; environmentId?: string | null }

const problems: Record<string, ComputerProblem> = {
  "?": "address", offline: "noNetwork", untailed: "tailscaleOff", nowhere: "unknownName", "example.com": "notTailscale", empty: "noServer", asleep: "noAnswer", router: "notVanish", alias: "otherName", office: "notLetIn",
};
let list: ComputerList = { computers: [], way: "open", stayConnected: false };
const listeners = new Set<(list: ComputerList) => void>();
const change = (patch: Partial<ComputerList>) => {
  list = { ...list, ...patch };
  for (const listener of listeners) queueMicrotask(() => listener(list));
};
let made = 0;
const address = (host: string, port: string) => (port && port !== "8264" ? `${host}:${port}` : host);

export const OtherApps = {
  place: (name: string) => `copies/${name}`,
  takePhoto: async (): Promise<{ file: File; size: { width: number; height: number } } | null> => ({ file: new File([new Uint8Array([1])], "photo.jpg", { type: "image/jpeg" }), size: { width: 1, height: 1 } }),
  save: async (_path: string) => true,
  async share(_path: string) {},
  offer(_links: { title: string; link: string }[]) {},
};

export const Computers = {
  usualPort: () => 8264,
  now: () => list,
  onChange(listener: (list: ComputerList) => void) {
    listeners.add(listener);
    return () => void listeners.delete(listener);
  },
  discover(listener: (search: ComputerSearch) => void) {
    let active = true;
    const pc = list.computers.length ? { name: "Workshop", host: "100.72.11.9", port: "9100", environmentId: "workshop" }
      : { name: "Studio PC", host: "100.72.11.5", port: "8264", environmentId: "studio" };
    queueMicrotask(() => {
      if (active) listener({ way: list.way, looking: false, found: list.computers.some((item) => item.address === pc.host) ? [] : [pc] });
    });
    return () => { active = false; };
  },
  async ask(host: string, _port: string): Promise<ComputerAnswer> {
    const problem = problems[host.trim()];
    if (problem) return { problem, said: problem === "notLetIn" ? "This device belongs to another Tailscale user than the PC running Vanish. Only your own devices can connect." : null };
    return { name: host.trim().toUpperCase(), environmentId: host.trim().toLowerCase() };
  },
  add(host: string, port: string, label: string, _environmentId: string | null) {
    const id = `computer-${++made}`;
    change({ computers: [...list.computers, { id, label, address: address(host, port), phase: "connected" }] });
    return id;
  },
  edit(id: string, host: string, port: string, label: string, _environmentId: string | null) {
    change({ computers: list.computers.map((computer) => (computer.id === id ? { ...computer, label, address: address(host, port) } : computer)) });
  },
  remove: (id: string) => change({ computers: list.computers.filter((computer) => computer.id !== id) }),
  retry: (id: string) => change({ computers: list.computers.map((computer) => (computer.id === id ? { ...computer, phase: "connecting", problem: null } : computer)) }),
  stayConnected(on: boolean) {
    change({ stayConnected: on });
    return on;
  },
  setNotices(_sound: boolean, _onlyWhenNeeded: boolean) {},
};
