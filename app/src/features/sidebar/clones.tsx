// Tells how far the repositories are that a server clones, wherever the user is in the app.
import { cleanup, effect, signal, untracked, type Accessor } from "nsh";
import { Live, NewProjects, ProjectClones, type ProjectClone } from "vanish-native";
import { attempt, client, navigate, route } from "../../shell/api";
import { followInstance } from "../../shell/instance";
import { dismissToast, toast, type ToastOptions } from "../../ui";

const toastId = (server: string, clone: ProjectClone) => `clone/${server}/${clone.projectId}`;

/** The clones of each server, and the projects whose files are on their way. */
const followed = signal<ReadonlyMap<string, Accessor<readonly ProjectClone[]>>>(new Map());
const copying = signal<ReadonlySet<string>>(new Set());

/** Why a chat cannot begin in a project yet: its repository or its files are still on their way. */
export function projectNotReady(server: string, projectId: string | null): string | null {
  const clone = followed().get(server)?.().find((one) => one.projectId === projectId);
  if (clone && clone.state !== "done") return clone.state === "running" ? "Cloning repository" : "Repository not cloned";
  return copying().has(`${server}/${projectId}`) ? "Copying files" : null;
}

/** What waits for a clone that was just started. */
const waiting = signal<ReadonlyMap<string, { project: string; then: () => void }>>(new Map());

/** Runs `then` once the clone is whole, with its files, also after a retry; never when it was cancelled. */
export function whenCloned(server: string, projectId: string, then: () => void) {
  if (Live.fixtures()) then();
  else waiting.update((all) => new Map(all).set(`${server}/${projectId}`, { project: projectId, then }));
}

/** Waits for the files that go along with a clone, and says which are missing in the end. */
export async function bringFiles(server: string, projectId: string, label: string, bring: () => Promise<string[]>) {
  const key = `${server}/${projectId}`;
  copying.update((all) => new Set(all).add(key));
  const missing = await bring().catch((error) => [String(error instanceof Error ? error.message : error)]);
  copying.update((all) => new Set([...all].filter((one) => one !== key)));
  if (missing.length === 0) return;
  toast({ id: `files/${key}`, type: "error", title: `Could not copy ${missing.length === 1 ? "a file" : `${missing.length} files`} to ${label}`, description: missing.join("\n"), timeout: 0 });
}

function notice(server: string, clone: ProjectClone): ToastOptions {
  const project = clone.projectId;
  const retry = { label: "Retry", onPress: () => void attempt("Could not clone again", NewProjects.retryClone(server, project)) };
  const remove = {
    label: "Remove project",
    onPress: () =>
      void attempt("Could not remove the project", NewProjects.removeClone(server, project)).then((removed) => {
        const at = untracked(route);
        if (removed && at.name === "draft" && at.projectId === project) navigate({ name: "home" });
      }),
  };
  switch (clone.state) {
    case "running":
      return {
        type: "info",
        title: `Cloning ${clone.name}`,
        description: clone.detail ?? undefined,
        timeout: 0,
        actions: [{ label: "Cancel", onPress: () => void attempt("Could not cancel the clone", NewProjects.cancelClone(server, project)) }],
      };
    case "done":
      return {
        type: "success",
        title: `Cloned ${clone.name}`,
        description: clone.path,
        timeout: 8000,
        actions: [{ label: "Open project", onPress: () => navigate({ name: "draft", server, projectId: project }) }],
      };
    case "failed":
      return { type: "error", title: `Failed to clone ${clone.name}`, description: clone.detail ?? "The clone failed.", timeout: 0, actions: [retry, remove] };
    case "cancelled":
      return { type: "info", title: `Cancelled cloning ${clone.name}`, description: clone.path, timeout: 0, actions: [retry, remove] };
  }
}

function ServerClones(props: { server: string }) {
  const server = untracked(() => props.server);
  const clones = followInstance(new ProjectClones(server));
  followed.update((all) => new Map(all).set(server, clones));
  cleanup(() => followed.update((all) => new Map([...all].filter(([, own]) => own !== clones))));
  // What each notice said last, and those the user closed: they stay closed until the state changes.
  const said = new Map<string, string>();
  const closed = new Set<string>();
  // Notices live outside the tree, so an effect brings them up to date.
  effect(() => {
    const seen = new Set<string>();
    for (const clone of clones()) {
      const id = toastId(server, clone);
      const step = `${id}/${clone.startedAt}/${clone.state}`;
      const text = `${step}/${clone.detail}`;
      seen.add(id);
      if (said.get(id) === text) continue;
      // A clone that had ended before this window opened is old news.
      const old = !said.has(id) && clone.state === "done";
      said.set(id, text);
      if (!old && !closed.has(step)) toast({ id, ...notice(server, clone), onDismiss: () => closed.add(step) });
    }
    for (const id of said.keys()) {
      if (seen.has(id)) continue;
      said.delete(id);
      dismissToast(id);
    }
  });
  // The server forgets a finished clone soon, while files may still be on their way.
  const last = new Map<string, ProjectClone["state"]>();
  effect(() => {
    for (const [key, { project, then }] of waiting()) {
      if (!key.startsWith(`${server}/`)) continue;
      const clone = clones().find((one) => one.projectId === project);
      const state = clone?.state ?? last.get(key);
      if (state === undefined) continue;
      last.set(key, state);
      const isOver = state === "cancelled" || (state !== "done" && !clone);
      if (!isOver && projectNotReady(server, project) !== null) continue;
      last.delete(key);
      untracked(() => {
        waiting.update((all) => new Map([...all].filter(([one]) => one !== key)));
        if (!isOver) then();
      });
    }
  });
  return null;
}

export function CloneNotices() {
  if (Live.fixtures()) return null;
  return (
    <Each of={client().connections()} key={(connection) => connection.server}>
      {(connection) => <ServerClones server={connection().server} />}
    </Each>
  );
}
