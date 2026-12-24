// Tells how far the repositories are that a server clones, wherever the user is in the app.
import { cleanup, effect, signal, untracked } from "nsh";
import { Live, NewProjects, ProjectClones, type ProjectClone } from "vanish-native";
import { attempt, client, navigate, route } from "../../shell/api";
import { dismissToast, toast, type ToastOptions } from "../../ui";

const toastId = (server: string, clone: ProjectClone) => `clone/${server}/${clone.projectId}`;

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
  const feed = new ProjectClones(server);
  const clones = signal(feed.now());
  const stop = feed.onChange(() => clones.set(feed.now()));
  cleanup(() => {
    stop();
    feed.dispose();
  });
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
