// What the buttons, the menus and the questions do, and what they say when it fails.
import { signal, untracked } from "nsh";
import { Git, type GitActionKind, type GitPlace, type GitQuestion, type GitRun, type WorktreeCommand, type LeftWorktree } from "vanish-native";
import { findProject, findThread, route, setDraft, type ChatRef } from "../../shell/api";
import { toast, windowInFront } from "../../ui";
import { errorText } from "./data";

export type GitDialog =
  | { kind: "commit"; place: GitPlace }
  | { kind: "question"; place: GitPlace; run: GitRun; question: GitQuestion }
  | { kind: "upload"; address: string; done: (approved: boolean) => void }
  | { kind: "approve"; name: string; commands: readonly WorktreeCommand[]; done: (approved: boolean) => void }
  | { kind: "left"; left: LeftWorktree; done: (answer: WorktreeFate | null) => void };

/** What becomes of a worktree when its last chat is deleted. */
export type WorktreeFate = "delete" | "keep";

export const gitDialog = signal<GitDialog | null>(null);
export const closeGitDialog = () => gitDialog.set(null);

/** Where the commit message of a folder is kept while it is typed. */
export const messageKey = (server: string, folder: string | null | undefined) => `git/commit/${server}/${folder ?? ""}`;

const failed = (title: string, error: unknown) => void toast({ type: "error", title, description: errorText(error) || "An error occurred." });

/** Review follows the default-branch choice and precedes both steps of commit and push. */
async function push(place: GitPlace, run: GitRun): Promise<boolean> {
  const page = untracked(route);
  const window = windowInFront();
  const here = () => untracked(route) === page && windowInFront() === window;
  const review = await Git.reviewPush(place, run);
  try {
    if (!here() || untracked(gitDialog)) return false;
    const address = review.address();
    const approved = address === null || await new Promise<boolean>((done) => gitDialog.set({ kind: "upload", address, done }));
    return await review.proceed(approved && here());
  } finally {
    review.dispose();
  }
}

/** The message typed for the action stays until it worked. */
export async function runNow(place: GitPlace, run: GitRun, draftKey?: string): Promise<void> {
  try {
    const done = run.action === "push" || run.action === "commitPush" ? await push(place, run) : await Git.run(place, run);
    if (done && draftKey) setDraft(draftKey, "");
  } catch (error) {
    failed("Action failed", error);
  }
}

/** Pushing to the default branch is asked first. */
export function run(place: GitPlace, action: GitActionKind) {
  if (action === "pull") return void Git.pull(place).catch((error) => failed("Pull failed", error));
  const asked: GitRun = { action, message: null, newBranch: false, chosenFiles: false };
  const question = Git.question(place, action);
  if (question) gitDialog.set({ kind: "question", place, run: asked, question });
  else void runNow(place, asked);
}

export const initialize = (place: GitPlace) => void Git.init(place).catch((error) => failed("Git initialization failed", error));

/**
 * Asks once whether a project may run its own commands for worktrees. False: the user did not
 * agree, or it could not be saved, and nothing may be sent.
 */
export async function approveWorktreeCommands(server: string, project: string): Promise<boolean> {
  let commands: WorktreeCommand[];
  try {
    commands = await Git.layoutCommands(server, project);
  } catch (error) {
    failed("Could not read the project's worktree commands", error);
    return false;
  }
  if (commands.every((command) => command.approved)) return true;
  const name = untracked(() => findProject(server, project))?.title ?? "This project";
  const agreed = await new Promise<boolean>((done) => gitDialog.set({ kind: "approve", name, commands: commands.filter((command) => !command.approved), done }));
  if (!agreed) return false;
  try {
    await Git.approveLayoutCommands(server, project, commands);
    return true;
  } catch (error) {
    failed("Could not approve the worktree layout command.", error);
    return false;
  }
}

/**
 * Before a chat is deleted: asks about the worktree that only this chat uses. What it returns
 * is called once the chat is gone. Null: the user backed out, and the chat stays too.
 */
export async function askAboutWorktree(chat: ChatRef): Promise<(() => Promise<void>) | null> {
  const left: LeftWorktree | null = await Git.leftWorktree(chat.server, chat.thread).catch(() => null);
  const project = untracked(() => findThread(chat))?.projectId;
  if (!left || !project) return async () => {};
  const fate = await new Promise<WorktreeFate | null>((done) => gitDialog.set({ kind: "left", left, done }));
  if (!fate) return null;
  if (fate === "keep") return async () => {};
  return () => deleteWorktree(chat.server, project, left.path, left.folder);
}

/** What goes for good with a worktree, a line for each repository. */
export const worktreeLosses = (server: string, path: string): Promise<string[]> => Git.worktreeLosses(server, path);

/** Deletes the folder of a worktree with everything that is not committed: ask first. Its branch stays. */
export async function deleteWorktree(server: string, project: string, path: string, folder: string) {
  try {
    await Git.removeWorktree(server, project, path);
  } catch (error) {
    toast({ type: "error", title: "Failed to delete worktree", description: `Could not remove ${folder}. ${errorText(error)}` });
  }
}
