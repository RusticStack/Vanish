// The limits that the servers know of already, for the Usage button. Nobody is asked for them.
import { cleanup, signal, Storage, type Accessor } from "nsh";
import { LimitRings, Live, type LimitRing } from "vanish-native";
import { liveValue } from "./live";

const HOUR = 3_600_000;

/** Invented ones, or those a test asks for in the storage. */
function invented(): Accessor<readonly LimitRing[]> {
  const from = Date.now();
  const rings = signal<readonly LimitRing[]>([
    { provider: "codex", short: { left: 18, tone: "warning", resetsAt: from + 1.6 * HOUR }, week: { left: 59, resetsAt: from + 76 * HOUR } },
    { provider: "claude", account: "Claude Work", short: { left: 6, tone: "error", resetsAt: from + 0.7 * HOUR }, week: { left: 52, resetsAt: from + 55 * HOUR } },
  ]);
  void Storage.getItem("vanish.sample.rings").then((text) => text && rings.set(JSON.parse(text)));
  return rings;
}

/** A ring for each vendor whose limits are known, while the caller lives. */
export function followRings(): Accessor<readonly LimitRing[]> {
  if (Live.fixtures()) return invented();
  const rust = new LimitRings();
  cleanup(() => rust.dispose());
  return liveValue({ now: () => rust.now(), onChange: (hear: (rings: LimitRing[]) => void) => rust.onChange(hear) });
}
