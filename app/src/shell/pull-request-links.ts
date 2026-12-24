// Pull requests linked to a thread: the user links one, takes it off, or lets the agent stop watching it.
import { signal } from "nsh";
import { ChatPulls, type ChatPullLink, type PullRequestName } from "vanish-native";
import { attempt, findThread, type ChatRef } from "./api";

// Counts what was changed from here: a thread's row shows only its first pull request.
const changes = signal(0);
const changed = async (done: Promise<boolean>) => {
  const worked = await done;
  if (worked) changes.update((times) => times + 1);
  return worked;
};

/** What the thread keeps of the pull request at an address, or null when it is not linked. */
export function linkedPullRequest(chat: ChatRef, address: string): ChatPullLink | null {
  changes();
  findThread(chat);
  return ChatPulls.linked(chat.server, chat.thread, address);
}

export const linkPullRequest = (chat: ChatRef, address: string) => changed(attempt("Could not link the pull request", ChatPulls.link(chat.server, chat.thread, address)));

export const unlinkPullRequest = (chat: ChatRef, pull: PullRequestName) => changed(attempt("Could not unlink the pull request", ChatPulls.unlink(chat.server, chat.thread, pull)));

export const watchPullRequest = (chat: ChatRef, pull: PullRequestName, watching = true) =>
  changed(attempt(watching ? "Could not watch the pull request" : "Could not stop watching the pull request", ChatPulls.watch(chat.server, chat.thread, pull, watching)));

export const stopWatching = (chat: ChatRef, pull: PullRequestName) => watchPullRequest(chat, pull, false);
