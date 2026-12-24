// Stand-in for the Workflows part of the Rust module; its types are those of
// ext/vanish-native/src/workflows/shown.rs. The screens show their own invented data.
import type { ListChange } from "./types";

export type WorkflowTone = "input" | "failed" | "working" | "quiet" | "done";
export type WorkflowItem = "work" | "issue" | "pullRequest";
export type WorkflowLineKind = "step" | "quick" | "fork" | "question" | "pause" | "end";
export type WorkflowLineTone = "working" | "input" | "quiet" | "done" | "failed" | "ended";
export type WorkflowCardKind = "step" | "agent" | "answer" | "sleep" | "wait" | "run" | "quick" | "pause" | "end";
export type WorkflowReferenceMark = "link" | "thread" | "issue" | "issueClosed" | "pullRequest" | "pullRequestMerged" | "pullRequestClosed";
export type WorkflowListState = "loading" | "off" | "shown";

export interface WorkflowFilter { allRuns: boolean; text: string; kind?: string | null; newestFirst: boolean; workflow?: string | null; skipped: boolean }
export interface WorkflowRow {
  runId: string; title: string; item: WorkflowItem; phase: string; tone: WorkflowTone; since: number;
  aliveAt?: number | null; done: number; ended: boolean; question?: string | null; answered?: string | null;
}
export interface WorkflowKind { kind: string; label: string; count: number }
export interface WorkflowFacts {
  state: WorkflowListState; away: boolean; error?: string | null; empty: boolean; problem: boolean; revision: number;
  waiting: number; skipped: number; answered: number; kinds: WorkflowKind[]; workflows: string[];
}
export interface WorkflowChoice { value: string; description?: string | null; needsReason: boolean }
export interface WorkflowLink { label: string; url: string }
export interface WorkflowAgent { thread: string; environment?: string | null }
export interface WorkflowQuestion {
  key: string; runId: string; name: string; title: string; body?: string | null; choices: WorkflowChoice[]; links: WorkflowLink[];
  kind: string; askedAt: number; agent?: WorkflowAgent | null; open: boolean;
}
export interface WorkflowReference { key: string; mark: WorkflowReferenceMark; label: string; title: string; url?: string | null; thread?: string | null }
export interface WorkflowPause { step?: string | null; attempts: number; reason?: string | null; at: number; resumesAt?: number | null; kept: boolean }
export interface WorkflowRunHead {
  runId: string; title: string; workflow: string; retired: boolean; word: string; tone: WorkflowTone;
  startedAt: number; endedAt?: number | null; parent?: string | null; parentTitle?: string | null;
  references: WorkflowReference[]; questions: WorkflowQuestion[]; pause?: WorkflowPause | null; shown?: string | null;
}
export interface WorkflowRunState { head?: WorkflowRunHead | null; error?: string | null; reads: number }
export interface WorkflowLine {
  kind: WorkflowLineKind; tone: WorkflowLineTone; inside: boolean; last: boolean; name: string; note?: string | null; verb?: string | null;
  wakesAt?: number | null; startedAt: number; endedAt?: number | null; workflow?: string | null; agent?: WorkflowAgent | null;
}
export interface WorkflowFact { label?: string | null; value: string }
export interface WorkflowAnswer { who?: string | null; choice: string; reason?: string | null; at?: number | null }
export interface WorkflowQuickStep { name: string; facts: WorkflowFact[] }
export interface WorkflowCard {
  key: string; kind: WorkflowCardKind; tone: WorkflowLineTone; name: string; words?: string | null; startedAt: number; endedAt?: number | null;
  wakesAt?: number | null; attempts: number; problem?: string | null; said?: string | null; start?: string | null; facts: WorkflowFact[];
  answer?: WorkflowAnswer | null; agent?: WorkflowAgent | null; run?: string | null; workflow?: string | null;
  steps: WorkflowQuickStep[]; references: WorkflowReference[];
}
export interface WorkflowEvidence { name: string; text: string; failed: boolean }
export interface WorkflowProblem { message: string; line?: number | null }
export interface WorkflowFile { name: string; source: string; workflows: string[]; problems: WorkflowProblem[] }
export interface WorkflowFiles { directory: string; files: WorkflowFile[]; problems: WorkflowProblem[] }
export interface WorkflowFileChange { changed: boolean; problems: WorkflowProblem[] }

const real = (): never => {
  throw new Error("only in the app built with Rust");
};
const none = () => () => {};

export class WorkflowList {
  constructor(_server: string) {}
  show(_filter: WorkflowFilter): void {}
  keys(): string[] { return []; }
  row(_key: string): WorkflowRow | null { return null; }
  onChange(_listener: (change: ListChange) => void): () => void { return none(); }
  facts(): WorkflowFacts { return real(); }
  onFacts(_listener: (facts: WorkflowFacts) => void): () => void { return none(); }
  question(_key: string): WorkflowQuestion | null { return null; }
  answered(_key: string, _choice: string): void {}
  forgetAnswers(): void {}
  dispose(): void {}
}

export class WorkflowStory {
  constructor(_server: string, _run: string) {}
  now(): WorkflowRunState { return real(); }
  onState(_listener: (state: WorkflowRunState) => void): () => void { return none(); }
  keys(): string[] { return []; }
  row(_key: string): WorkflowLine | null { return null; }
  onChange(_listener: (change: ListChange) => void): () => void { return none(); }
  card(_key: string): WorkflowCard | null { return null; }
  evidence(): WorkflowEvidence[] { return []; }
  dispose(): void {}
}

export interface WorkflowsModule {
  answer(server: string, run: string, name: string, choice: string, reason?: string | null): Promise<void>;
  resume(server: string, run: string): Promise<void>;
  cancel(server: string, run: string): Promise<void>;
  files(server: string): Promise<WorkflowFiles>;
  saveFile(server: string, name: string, source: string): Promise<WorkflowFileChange>;
  deleteFile(server: string, name: string): Promise<WorkflowFileChange>;
}
export const Workflows: WorkflowsModule = { answer: real, resume: real, cancel: real, files: real, saveFile: real, deleteFile: real };
