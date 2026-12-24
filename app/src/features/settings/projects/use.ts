// What Rust keeps for a project, as a signal.
import { effect, signal, untracked } from "nsh";
import type { SettingsScope } from "vanish-native";

export interface At {
  server: string;
  project: string;
}

interface PerProject<P, T> {
  now(server: string, project: P): T;
  onChange(server: string, project: P, listener: (value: T) => void): () => void;
}

export function projectValue<P extends string | null, T>(source: PerProject<P, T>, at: () => { server: string; project: P }) {
  const value = signal<T>(source.now(untracked(at).server, untracked(at).project));
  effect(() => {
    const { server, project } = at();
    untracked(() => value.set(source.now(server, project)));
    source.onChange(server, project, value.set);
  });
  return value;
}

/** The chosen project, or null while the page is about all of them. */
export const projectOf = (scope: SettingsScope): At | null => (scope.server && scope.project ? { server: scope.server, project: scope.project } : null);
