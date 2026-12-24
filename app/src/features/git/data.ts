// The Git of a chat's folder, kept in Rust: see ext/vanish-native/src/git.rs.
import { cleanup, computed, effect, untracked, type Accessor } from "nsh";
import { ChatRepositories, Git, Live, type ChatRepository, type GitPlace } from "vanish-native";
import type { ChatRef } from "../../shell/api";
import { instanceState } from "../../shell/instance";
import { startGitFixture } from "./fixture";
import { chosenWorktree } from "./workspace";

let begun = false;

/** Invented repositories, for tests and pictures. */
export function begin() {
  if (begun) return;
  begun = true;
  if (Live.fixtures()) startGitFixture();
}

export const placeOf = (chat: ChatRef, folder: string | null = null): GitPlace => ({ server: chat.server, thread: chat.thread, folder });

/** Where a chat works, or where a new chat of the project would. Reactive. */
export function placeFor(props: { chat: ChatRef | null; server: string; projectId: string | null }): GitPlace {
  if (props.chat) return placeOf(props.chat);
  return { server: props.server, project: props.projectId, worktree: chosenWorktree(props.server, props.projectId) };
}

interface Source<T> {
  now(): T;
  onChange(listener: () => void): () => void;
  dispose(): void;
}

/** A state kept in Rust for the place shown now; another place starts another source. */
export function follow<K, T>(place: () => K, make: (place: K) => Source<T>): Accessor<T> {
  begin();
  const key = computed(() => JSON.stringify(place()));
  const source = computed(() => {
    key();
    return untracked(() => {
      const rust = make(place());
      return instanceState(rust, () => rust.now());
    });
  });
  effect(() => cleanup(source().end));
  return () => source().state();
}

/** The repositories a chat works in beside its own folder. */
export function chatRepositories(chat: Accessor<ChatRef>): Accessor<readonly ChatRepository[]> {
  const state = follow(() => placeOf(chat()), (at) => new ChatRepositories(at));
  return () => state().shown;
}

/** What was added to a new chat stays with it once it is sent as `chat`. */
export const keepRepositories = (projectId: string | null, chat: ChatRef) => Git.keepRepositories({ server: chat.server, project: projectId }, placeOf(chat));

export const errorText = (error: unknown) => (error instanceof Error ? error.message : String(error));
