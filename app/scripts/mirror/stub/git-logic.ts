// Stand-in for rust/crates/vanish-client/src/git: what the buttons and lines say.
import type { CheckoutState, GitAction, GitChanges, GitMenuLine, GitNotice, GitQuestion, GitActionKind } from "./git";

export interface Status {
  repository: boolean; branch: string | null; isDefault: boolean; origin: boolean; upstream: boolean; ahead: number; behind: number;
  files: { path: string; insertions: number; deletions: number }[]; branchChanges: { base: string; insertions: number; deletions: number } | null;
}
export const NO_ORIGIN = 'Add an "origin" remote before pushing.';
const BUSY = "Git action in progress.", AWAY = "Not connected.", UNKNOWN = "Git status is unavailable.", DONE = "Branch is up to date. No action needed.";
const say = (kind: GitActionKind, label: string, reason: string | null = null): GitAction => ({ kind, label, reason });

export function quickAction(s: Status | null, busy: boolean, connected: boolean): GitAction {
  if (busy) return say("commit", "Commit", BUSY);
  if (!connected) return say("commit", "Commit", AWAY);
  if (!s) return say("commit", "Commit", UNKNOWN);
  if (s.branch === null) return say("commit", "Commit", "Create and checkout a ref before pushing.");
  if (s.files.length > 0) return s.behind > 0 || !s.origin ? say("commit", "Commit") : say("commitPush", "Commit & push");
  if (!s.upstream) return !s.origin ? say("push", "Push", NO_ORIGIN) : s.ahead === 0 ? say("push", "Push", "No local commits to push.") : say("push", "Push");
  if (s.ahead > 0 && s.behind > 0) return say("sync", "Sync ref", "Branch has diverged from upstream. Rebase/merge first.");
  if (s.behind > 0) return say("pull", "Pull");
  if (s.ahead > 0) return say("push", "Push", s.origin ? null : NO_ORIGIN);
  return say("commit", "Commit", DONE);
}
export function menu(s: Status | null, busy: boolean, connected: boolean): GitMenuLine[] {
  const every = busy ? BUSY : !connected ? AWAY : !s ? UNKNOWN : null;
  const commit = every ?? (s!.files.length > 0 ? null : "Worktree is clean. Make changes before committing.");
  const push = every ?? (s!.branch === null ? "Detached HEAD: check out a branch before pushing." : s!.behind > 0 ? "Branch is behind upstream. Pull/rebase before pushing." : !s!.origin ? NO_ORIGIN : s!.ahead === 0 ? "No local commits to push." : null);
  return [{ kind: "commit", label: "Commit", reason: commit }, { kind: "push", label: "Push", reason: push }];
}
export function notices(s: Status | null, error: string | null): GitNotice[] {
  const out: GitNotice[] = [];
  if (s?.repository && s.branch === null) out.push({ error: false, text: "Detached HEAD: create and check out a branch to enable push." });
  if (s && s.branch !== null && s.files.length === 0 && s.behind > 0 && s.ahead === 0) out.push({ error: false, text: "Behind upstream. Pull/rebase first." });
  if (error) out.push({ error: true, text: error });
  return out;
}
const kindOf = (path: string) => /(^|\/)(__mocks__|mocks?|fixtures)\//.test(path) ? "Mocks" : /(\.|_)(test|spec)\.|(^|\/)tests?\//.test(path) ? "Tests" : /(lock\.json|\.lock|\.generated\.|(^|\/)dist\/)/.test(path) ? "Generated" : /\.(md|mdx|txt)$/.test(path) ? "Docs" : "Code";
export function changes(s: Status | null): GitChanges | null {
  if (!s) return null;
  const sum = (key: "insertions" | "deletions") => s.files.reduce((n, f) => n + f[key], 0);
  const tree = { insertions: sum("insertions"), deletions: sum("deletions") };
  const b = s.branchChanges;
  if (b && (b.insertions || b.deletions || !(tree.insertions || tree.deletions))) return { label: "vs " + b.base, insertions: b.insertions, deletions: b.deletions, byKind: false, breakdown: [] };
  const breakdown = ["Code", "Tests", "Mocks", "Generated", "Docs"].map((label) => { const files = s.files.filter((f) => kindOf(f.path) === label); return { label, insertions: files.reduce((n, f) => n + f.insertions, 0), deletions: files.reduce((n, f) => n + f.deletions, 0) }; }).filter((l) => l.insertions || l.deletions);
  return { label: "Uncommitted", ...tree, byKind: breakdown.length > 0, breakdown };
}
export function question(s: Status | null, action: GitActionKind): GitQuestion | null {
  if (!s || !s.isDefault || s.branch === null || (action !== "push" && action !== "commitPush")) return null;
  const b = s.branch, commits = action === "commitPush" && s.files.length > 0;
  const own = `Create a branch yourself or continue on ${b}.`;
  const noBranch = s.files.length === 0 ? `There are no changes to commit, so a feature branch can't be named. ${own}` : action === "push" ? `This action doesn't commit your changes, so a feature branch can't be named. ${own}` : null;
  const rest = `on "${b}". You can continue on this ref or create a feature ref and run the same action there.`;
  return commits
    ? { title: "Commit & push to default ref?", text: `This action will commit and push changes ${rest}`, go: `Commit & push to ${b}`, noBranch }
    : { title: "Push to default ref?", text: `This action will push local commits ${rest}`, go: `Push to ${b}`, noBranch };
}
export const quiet = (ran: boolean, state: Pick<CheckoutState, "action" | "running" | "error" | "changes" | "done">) => !ran && !state.running && !state.done && !state.error && !!state.action.reason && !state.changes?.insertions && !state.changes?.deletions;
