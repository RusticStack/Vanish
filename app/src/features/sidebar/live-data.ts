// The sidebar of the real servers: the module `Sidebar` of vanish-native, as signals.
import { batch, signal, untracked } from "nsh";
import { Sidebar, type SidebarProject, type SidebarRow } from "vanish-native";
import { liveList, liveValue, type LiveList } from "../../shell/api";
import { hour24 } from "./clock";
import type { SidebarData } from "./data";

/** Typing goes on for a moment before the servers are asked. */
const PAUSE = 200;
const DAY = 86_400_000;

/** For a row that left before it was ever drawn: it has no part, so nothing of it shows. */
const LEFT: SidebarRow = { kind: "thread", depth: 0 };

/** Pickers need the whole order. Badges follow only their own project. */
function liveProjects() {
  const projects = signal(Sidebar.projects());
  const positions = (all: SidebarProject[]) => new Map(all.map(({ key }, i) => [key, i]));
  let at = positions(untracked(projects));
  const row = (key: string) => {
    const i = at.get(key);
    return i === undefined ? null : untracked(projects)[i] ?? null;
  };
  const choices: LiveList<SidebarProject> = liveList({
    keys: () => [...at.keys()],
    row,
    onChange: (apply) => Sidebar.onProjects((change) => {
      batch(() => {
        apply(change);
        const bulk = change.splices.some(({ keys }) => keys.length > 1 && keys.length >= at.size);
        const updates = bulk
          ? Sidebar.projects().map((project) => [project.key, project] as const)
          : change.changed.map((key) => [key, Sidebar.project(key)] as const);
        // Rust can be ahead of the splice that takes a project away.
        if (change.splices.length || updates.some(([, project]) => !project)) {
          const changed = new Map(updates);
          const next = untracked(choices.keys).flatMap((key) => {
            if (bulk || changed.has(key)) return changed.get(key) ?? [];
            return row(key) ?? Sidebar.project(key) ?? [];
          });
          at = positions(next);
          projects.set(next);
        } else {
          const next = untracked(projects).slice();
          for (const [key, project] of updates) {
            const i = at.get(key);
            if (i !== undefined && project) next[i] = project;
          }
          projects.set(next);
        }
      });
    }),
  });
  return { projects, project: choices.find };
}

export function liveSidebar(): SidebarData {
  const list = liveList(Sidebar);
  const summary = liveValue({ now: Sidebar.summary, onChange: Sidebar.onSummary });
  const choices = liveProjects();

  // A thread that wakes, or a grace period that ends, changes the list without any news.
  let waiting: number | null = null;
  const waitFor = (at: number | null | undefined) => {
    if (waiting !== null) clearTimeout(waiting);
    waiting = at == null ? null : setTimeout(tick, Math.min(Math.max(at - Date.now(), 0), DAY));
  };
  const tick = () => {
    waiting = null;
    Sidebar.tick();
    const next = Sidebar.summary().changesAt;
    // A time that has come and changes nothing is not waited for again.
    if (next != null && next > Date.now()) waitFor(next);
  };
  waitFor(untracked(summary).changesAt);
  Sidebar.onSummary(() => waitFor(Sidebar.summary().changesAt));

  const messages = signal<"idle" | "searching" | "failed">("idle");
  const answers = signal(0);
  let asking: number | null = null;
  const ask = async (query: string) => {
    asking = null;
    try {
      if (!(await Sidebar.searchMessages(query))) return;
      messages.set("idle");
    } catch {
      messages.set("failed");
    }
    answers.update((count) => count + 1);
  };

  return {
    keys: list.keys,
    row: (key) => list.row(key) ?? LEFT,
    jump: Sidebar.jump,
    step: Sidebar.step,
    focus: Sidebar.focus,
    threadRange: Sidebar.threadRange,
    summary,
    ...choices,
    lookForPicture: (project) => void Sidebar.lookForPicture(project),
    pictureFailed: Sidebar.pictureFailed,
    setOptions: Sidebar.setOptions,
    menu: Sidebar.menu,
    releaseSession: Sidebar.releaseSession,
    details: ({ server, thread }) => Sidebar.details(server, thread),
    snoozePresets: (server) => Sidebar.snoozes(server, -new Date().getTimezoneOffset(), hour24()),
    run: Sidebar.run,
    undo: Sidebar.undo,
    next: Sidebar.next,
    dropTarget: Sidebar.dropTarget,
    drop: Sidebar.drop,
    dropProject: Sidebar.dropProject,
    dropWorkspace: Sidebar.dropWorkspace,
    canSnoozeGroup: Sidebar.canSnoozeGroup,
    runGroup: Sidebar.runGroup,
    editGroup: Sidebar.editGroup,
    iconProblem: Sidebar.iconProblem,
    search: (query) => {
      answers();
      list.keys();
      return Sidebar.search(query);
    },
    recent: Sidebar.recent,
    latest: Sidebar.latest,
    searchProjects: Sidebar.searchProjects,
    rank: Sidebar.rank,
    lookUp: (query) => {
      if (asking !== null) clearTimeout(asking);
      const needed = Sidebar.searchesMessages(query);
      asking = needed ? setTimeout(() => void ask(query), PAUSE) : null;
      messages.set(needed ? "searching" : "idle");
    },
    messages,
    setProjectPinned: Sidebar.setProjectPinned,
    moveToProject: ({ server, thread }, project) => Sidebar.moveToProject(server, thread, project),
    places: ({ server, thread }, next, run) => Sidebar.places(server, thread, next, run ?? null),
    moveAway: ({ server, thread }, selection, stopFirst, prompt, revision) => Sidebar.moveAway(server, thread, selection, stopFirst ?? null, prompt, revision),
    becomeProject: ({ server, thread }) => Sidebar.becomeProject(server, thread),
  };
}
