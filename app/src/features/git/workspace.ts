// Where a new chat will work: the project's own folder, a worktree it shares, or a new one.
import { signal, untracked } from "nsh";

export interface WorkspaceChoice {
  /** `worktree`: a new worktree is made for the chat. */
  mode: "local" | "worktree";
  /** The branch to work on, or the one a new worktree starts from. Null: the current one. */
  branch: string | null;
  /** An existing worktree to work in instead of the project's folder. */
  worktreePath: string | null;
  /** A new worktree starts from the branch as it is on the remote. */
  startFromOrigin: boolean;
}

const initial: WorkspaceChoice = { mode: "local", branch: null, worktreePath: null, startFromOrigin: false };
const choices = signal<ReadonlyMap<string, WorkspaceChoice>>(new Map());
const keyOf = (server: string, projectId: string | null) => `${server}/${projectId ?? ""}`;

/** What the first message of a new chat is sent with. Reactive. */
export const workspaceChoice = (server: string, projectId: string | null): WorkspaceChoice =>
  choices().get(keyOf(server, projectId)) ?? initial;

export function setWorkspaceChoice(server: string, projectId: string | null, change: Partial<WorkspaceChoice>) {
  const next = new Map(untracked(choices));
  next.set(keyOf(server, projectId), { ...untracked(() => workspaceChoice(server, projectId)), ...change });
  choices.set(next);
}

/** Back to the start, once the chat is made. */
export function clearWorkspaceChoice(server: string, projectId: string | null) {
  const next = new Map(untracked(choices));
  if (next.delete(keyOf(server, projectId))) choices.set(next);
}
