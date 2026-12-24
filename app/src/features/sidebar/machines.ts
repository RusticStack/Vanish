// The computers that are short of memory, disk or processors. Rust says which and why; the
// choice to hide it is kept on this device.
import { signal, Storage } from "nsh";
import { Live, MachineWarnings, type ForcedStop, type HeavyThread, type HiddenWarning, type MachineWarning } from "vanish-native";
import { chatKey, liveValue, type ChatRef } from "../../shell/api";

export type { MachineWarning } from "vanish-native";

export interface Machines {
  /** Null while all is well. */
  warning(): MachineWarning | null | undefined;
  /** What to say about a chat whose agent is among the largest there. */
  note(chat: ChatRef): string | undefined;
  /** Hides the notice until a time, or without one until the problem ends. */
  hide(until?: number): void;
  stop(chat: ChatRef): Promise<ForcedStop | null | undefined>;
}

const KEY = "vanish.hidden-machine-warnings";
const DAY = 86_400_000;

const isHidden = (item: unknown): item is HiddenWarning => typeof item === "object" && item !== null && "server" in item && "kind" in item;

function live(): Machines {
  const warning = liveValue({ now: MachineWarnings.now, onChange: MachineWarnings.onChange });
  const index = (threads: HeavyThread[]) => new Map(threads.map((heavy) => [chatKey(heavy), heavy.note]));
  const notes = signal(index(MachineWarnings.heavy()));
  MachineWarnings.onHeavy((threads) => notes.set(index(threads)));

  // A warning that was hidden for a while comes back without any news.
  let waiting: number | null = null;
  const waitFor = (hidden: readonly HiddenWarning[]) => {
    if (waiting !== null) clearTimeout(waiting);
    const next = Math.min(...hidden.flatMap((item) => (item.until != null && item.until > Date.now() ? item.until : [])));
    waiting = Number.isFinite(next)
      ? setTimeout(() => {
          MachineWarnings.tick();
          waitFor(hidden);
        }, Math.min(next - Date.now() + 1, DAY))
      : null;
  };
  void Storage.getItem(KEY)
    .then((text) => {
      const stored: unknown = text ? JSON.parse(text) : null;
      if (!Array.isArray(stored)) return;
      const hidden = stored.filter(isHidden);
      MachineWarnings.setHidden(hidden);
      waitFor(hidden);
    })
    .catch((error) => console.warn("the hidden warnings could not be read", error));
  return {
    warning,
    note: (chat) => notes().get(chatKey(chat)),
    hide: (until) => {
      const hidden = MachineWarnings.hide(until);
      waitFor(hidden);
      void Storage.setItem(KEY, JSON.stringify(hidden)).catch((error) => console.warn("the hidden warnings could not be saved", error));
    },
    stop: ({ server, thread }) => MachineWarnings.forceStop(server, thread),
  };
}

const calm: Machines = { warning: () => null, note: () => undefined, hide: () => {}, stop: async () => null };

// Made here and not at the first use, see `data.ts`.
let source: Machines = Live.fixtures() ? calm : live();
export const machines = () => source;
/** For pictures and tests. */
export const provideMachines = (other: Machines) => void (source = other);
