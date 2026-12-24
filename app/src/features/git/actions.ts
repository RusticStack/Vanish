// What the buttons, the menus and the questions do, and what they say when it fails.
import { signal, untracked } from "nsh";
import { Git, type GitActionKind, type GitPlace, type GitQuestion, type GitRun, type WorktreeCommand, type LeftWorktree } from "vanish-native";
import { confirm, findProject, findThread, setDraft, type ChatRef } from "../../shell/api";
import { toast } from "../../ui";
import { errorText } from "./data";

/** What GitHost shows over the app. */
export type GitDialog =
  | { kind: "commit"; place: GitPlace }
  | { kind: "question"; place: GitPlace; run: GitRun; question: GitQuestion }
  | { kind: "approve"; server: string; project: string; name: string; commands: readonly WorktreeCommand[]; done: (approved: boolean) => void };

export const gitDialog = signal<GitDialog | null>(null);
export const closeGitDialog = () => gitDialog.set(null);

/** Where the commit message of a folder is kept while it is typed. */
export const messageKey = (server: string, folder: string | null | undefined) => `git/commit/${server}/${folder ?? ""}`;

const failed = (title: string, error: unknown) => void toast({ type: "error", title, description: errorText(error) || "An error occurred." });

/** Runs it without a question. The message typed for it stays until it worked. */
export async function runNow(place: GitPlace, run: GitRun, draftKey?: string): Promise<void> {
  try {
    if ((await Git.run(place, run)) && draftKey) setDraft(draftKey, "");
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
  const agreed = await new Promise<boolean>((done) => gitDialog.set({ kind: "approve", server, project, name, commands: commands.filter((command) => !command.approved), done }));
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
 * is called once the chat is gone.
 */
export async function askAboutWorktree(chat: ChatRef): Promise<() => Promise<void>> {
  const left: LeftWorktree | null = await Git.leftWorktree(chat.server, chat.thread).catch(() => null);
  const project = untracked(() => findThread(chat))?.projectId;
  const agreed =
    left !== null &&
    !!project &&
    (await confirm({
      title: "Delete the worktree too?",
      description: `This thread is the only one linked to this worktree:\n${left.folder}${left.uncommitted ? "\nIts uncommitted changes will be lost." : ""}`,
      confirmLabel: "Delete worktree",
      cancelLabel: "Keep worktree",
      destructive: true,
    }));
  if (!agreed) return async () => {};
  return async () => {
    try {
      await Git.removeWorktree(chat.server, project, left.path);
    } catch (error) {
      toast({ type: "error", title: "Failed to delete worktree", description: `Could not remove ${left.folder}. ${errorText(error)}` });
    }
  };
}
