// The Git of a chat's folder, kept in Rust: see ext/vanish-native/src/git.rs.
import { cleanup, computed, effect, linkedSignal, untracked, type Accessor } from "nsh";
import { ChatRepositories, Live, type ChatRepository, type GitPlace } from "vanish-native";
import type { ChatRef } from "../../shell/api";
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
  onChange(listener: (value: T) => void): () => void;
  dispose(): void;
}

/** A state kept in Rust for the place shown now; another place starts another source. */
export function follow<K, T>(place: () => K, make: (place: K) => Source<T>): Accessor<T> {
  begin();
  const key = computed(() => JSON.stringify(place()));
  const source = computed(() => {
    key();
    return make(untracked(place));
  });
  const value = linkedSignal(() => source().now());
  effect(() => {
    const at = source();
    const stop = at.onChange(value.set);
    cleanup(() => {
      stop();
      at.dispose();
    });
  });
  return value;
}

/** The repositories a chat works in beside its own folder. */
export function chatRepositories(chat: Accessor<ChatRef>): Accessor<readonly ChatRepository[]> {
  const state = follow(() => placeOf(chat()), (at) => new ChatRepositories(at));
  return () => state().shown;
}

export const errorText = (error: unknown) => (error instanceof Error ? error.message : String(error));
