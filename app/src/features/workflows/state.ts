// What the Workflows page shows. Kept while the app runs, so coming back finds it as it was.
import { batch, computed, signal, untracked } from "nsh";
import { client } from "../../shell/api";
import { workflows, type RunList, type WorkflowQuestion } from "./data";

export type Scope = "needsYou" | "all";

/** Which runs are listed. */
export const scope = signal<Scope>("all");

/** The runs, the files that define them, or one of the files. */
export type Place = { name: "runs" } | { name: "files"; everywhere: boolean } | { name: "file"; file: string; everywhere: boolean };
export const place = signal<Place>({ name: "runs" });

const picked = signal<string | null>(null);

/** The server whose workflows show. */
export const server = computed(() => {
  const all = client().connections();
  return (all.find((connection) => connection.server === picked()) ?? all[0])?.server ?? null;
});

export const serverLabel = (key: string) => client().connections().find((connection) => connection.server === key)?.label ?? key;

/** What the detail beside the list shows. */
export interface Shown {
  /** Its row, when the list has one. */
  key: string | null;
  run: string;
  question: string | null;
}
export const shown = signal<Shown | null>(null);
/** The run of the shown question lies over it. */
export const runOpen = signal(false);

/** The list of the page while it is mounted, for the bar above it. */
export const list = signal<RunList | null>(null);

export function pickServer(key: string) {
  if (key === untracked(server)) return;
  batch(() => {
    picked.set(key);
    shown.set(null);
    runOpen.set(false);
  });
}

/** Opens a file on the server it is on. */
export function openFile(on: string, file: string, everywhere: boolean) {
  batch(() => {
    pickServer(on);
    place.set({ name: "file", file, everywhere });
  });
}

/** Texts by question. Kept here, they outlive the page. */
function perQuestion() {
  const texts = signal<ReadonlyMap<string, string>>(new Map());
  return {
    of: (key: string) => texts().get(key) ?? null,
    set: (key: string, text: string | null) => {
      const next = new Map(untracked(texts));
      if (text === null) next.delete(key);
      else next.set(key, text);
      texts.set(next);
    },
  };
}

/** Reasons not sent yet. */
export const reasons = perQuestion();
/** Choices on their way to the server. */
export const sending = perQuestion();
/** Why an answer did not get there. */
export const refusals = perQuestion();

/** Sends a choice with its reason. Says why when it did not get there. */
export async function send(on: string, question: WorkflowQuestion, choice: string): Promise<string | null> {
  const { key } = question;
  if (untracked(() => sending.of(key)) !== null) return "It is still being sent.";
  batch(() => {
    refusals.set(key, null);
    sending.set(key, choice);
  });
  try {
    await workflows.answer(on, question, choice, (untracked(() => reasons.of(key)) ?? "").trim());
  } catch (error) {
    const why = error instanceof Error ? error.message : String(error);
    batch(() => {
      sending.set(key, null);
      refusals.set(key, why);
    });
    return why;
  }
  batch(() => {
    sending.set(key, null);
    reasons.set(key, null);
    untracked(list)?.answered(key, choice);
  });
  return null;
}
