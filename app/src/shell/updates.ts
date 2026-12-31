// New versions of Vanish: looked for when the app is opened or comes back to the front, at most once
// a day, or when somebody asks. nsh/updater checks, downloads and replaces the app; the files come
// from a computer with Vanish, which reads the public releases.
import { appInfo, effect, signal, untracked } from "nsh";
import { checkForUpdate, downloadUpdate, installAndRestart, shellInfo } from "nsh/updater";
import { LocalServer, Updates } from "vanish-native";
import { onPhone, toast } from "../ui";
import { client, type ChatRef } from "./client";
import { poppedOut } from "./front";
import { navigate, route, type Route } from "./navigation";
import { inFront } from "./notify";
import { setting, settingsLoaded } from "./settings";
import { remembered } from "./stored";

interface NewVersion {
  version: string;
  /** What changed, a line each. */
  notes: string;
  /** False where Vanish may not write to its own folder. */
  installs: boolean;
}

type UpdateStep = "idle" | "looking" | "downloading" | "waiting" | "installing";

/** What the page and the notice are made from. */
interface UpdateSource {
  /** The version of an installed copy; null in one that runs from its source. */
  installed(): string | null;
  look(): Promise<NewVersion | null>;
  download(progress: (percent: number | undefined) => void, cancel: AbortSignal): Promise<void>;
  /** Ends this computer's server once no agent works. False when it goes on. */
  makeWay(): Promise<boolean>;
  goOn(): void;
  /** Ends the app; on a phone it opens the system's own question. */
  install(): Promise<void>;
}

let source: UpdateSource = {
  installed: () => shellInfo().version ?? null,
  async look() {
    const { id, version } = appInfo();
    if (!Updates.prepare(id ?? "", version ?? "")) throw new Error("No computer with Vanish is connected.");
    const found = await checkForUpdate();
    return found && { version: found.version, notes: found.notes ?? "", installs: found.canInstall };
  },
  download: (progress, cancel) => downloadUpdate(({ received, total }) => progress(total ? (100 * received) / total : undefined), { signal: cancel }),
  makeWay: () => LocalServer.makeWay(),
  goOn: () => LocalServer.retry(),
  install: installAndRestart,
};

/** For tests and pictures. Call it before the app loads. */
export const pretendUpdates = (other: UpdateSource) => {
  source = other;
};

const DAY = 24 * 3_600_000;

interface Leaving {
  version: string;
  route: Route;
  windows: readonly ChatRef[];
}

const kept = remembered("vanish.updates", "what is known about updates", {
  lookedAt: 0,
  found: null as NewVersion | null,
  /** Why the last look or update failed. */
  trouble: null as string | null,
  /** The version whose notice was put away. */
  hidden: null as string | null,
  /** What was open when the app ended for an update. */
  leaving: null as Leaving | null,
});

const step = signal<UpdateStep>("idle");
const percent = signal<number | undefined>(undefined);
let cancel: AbortController | null = null;

export const updateStep = () => step();
/** 0 to 100, or undefined while the size is unknown. */
export const updateProgress = () => percent();
export const updateTrouble = () => kept.now().trouble;
export const lookedForUpdate = () => kept.now().lookedAt;
export const updatesItself = () => source.installed() !== null;

function isNewer(version: string, than: string) {
  const [a, b] = [version, than].map((text) => text.split(/[-+]/)[0]!.split(".").map(Number));
  for (let at = 0; at < 3; at++) if (a![at] !== b![at]) return a![at]! > b![at]!;
  return false;
}

/** The newer version, once one is known. Reactive. */
export const newVersion = () => {
  const { found } = kept.now();
  const installed = source.installed();
  return found && installed && isNewer(found.version, installed) ? found : null;
};

/** The same, until its notice is put away; again while something goes on with it. */
export const announcedVersion = () => (step() === "idle" && kept.now().hidden === newVersion()?.version ? null : newVersion());
export const hideUpdate = () => void kept.change({ hidden: untracked(newVersion)?.version ?? null });

function sentence(error: unknown) {
  const { code, message } = error as { code?: string; message?: string };
  if (code === "ERR_NSH_UPDATE_PERMISSION_REQUIRED") return "Android does not let Vanish install apps yet. Allow it in the system's settings and update again.";
  if (/signature does not match|has no latest\.json\.sig/.test(message ?? "")) return "The newest release is not signed with the key of Vanish, so it is not installed.";
  if (message?.startsWith("update download:")) return "What arrived is not the file that the release names, so nothing was changed.";
  // The updater puts the address in front of what the computer said.
  return (message ?? String(error)).replace(/^https:\S+: /, "");
}

async function during(first: UpdateStep, work: () => Promise<void>) {
  if (untracked(step) !== "idle" || !updatesItself()) return;
  step.set(first);
  try {
    await work();
    await kept.change({ trouble: null });
  } catch (error) {
    if ((error as Error).name !== "AbortError") await kept.change({ trouble: sentence(error) });
  } finally {
    step.set("idle");
  }
}

async function look() {
  await kept.change({ lookedAt: Date.now() });
  await kept.change({ found: await source.look() });
}

export const lookForUpdate = () => during("looking", look);

/** Downloads the new version, waits until no agent works, and starts it. */
export const update = () =>
  during("downloading", async () => {
    percent.set(undefined);
    cancel = new AbortController();
    // The newest one, which may not be the one that was found.
    await look();
    const found = untracked(newVersion);
    if (!found?.installs) return;
    await source.download(percent.set, cancel.signal);
    if (onPhone()) {
      step.set("installing");
      return source.install();
    }
    step.set("waiting");
    try {
      const gone = await source.makeWay();
      if (cancel.signal.aborted) return;
      if (!gone) throw new Error("The server on this computer did not end, so nothing was changed.");
      step.set("installing");
      await kept.change({ leaving: { version: found.version, route: untracked(route), windows: untracked(poppedOut) } });
      await source.install();
    } catch (error) {
      source.goOn();
      await kept.change({ leaving: null });
      throw error;
    }
  });

export function cancelUpdate() {
  cancel?.abort();
  if (untracked(step) === "waiting") source.goOn();
}

/** What was open before the update is open again, and whether it worked is said. */
async function comeBack(popOut: (chat: ChatRef) => void) {
  await kept.ready;
  const { leaving } = untracked(kept.now);
  if (!leaving) return;
  await kept.change({ leaving: null, trouble: null });
  navigate(leaving.route);
  leaving.windows.forEach(popOut);
  if (source.installed() === leaving.version) {
    toast({ id: "updated", type: "success", title: `Vanish is now version ${leaving.version}` });
  } else {
    await kept.change({ trouble: `Version ${leaving.version} could not be put in place. Vanish is still version ${appInfo().version ?? "unknown"}.` });
    toast({ id: "updated", type: "warning", title: "Vanish could not be updated", description: untracked(updateTrouble) ?? undefined, timeout: 0 });
  }
}

/** Call once as the app starts. `popOut` opens a chat in a window of its own. */
export function useUpdates(popOut: (chat: ChatRef) => void) {
  void comeBack(popOut);
  const local = LocalServer.key();
  const canAsk = () => client().connections().some((one) => one.connected && (onPhone() || one.server === local));
  effect(() => {
    if (!inFront() || !settingsLoaded() || setting("firstRunPending") || !canAsk()) return;
    void kept.ready.then(() => {
      if (Date.now() - untracked(kept.now).lookedAt >= DAY) void lookForUpdate();
    });
  });
}
