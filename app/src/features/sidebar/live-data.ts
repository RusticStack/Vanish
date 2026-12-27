// The sidebar of the real servers: the module `Sidebar` of vanish-native, as signals.
import { batch, signal, untracked, type Signal } from "nsh";
import { Sidebar, type SidebarProject, type SidebarRow } from "vanish-native";
import { liveList, liveValue } from "../../shell/api";
import { hour24 } from "./clock";
import type { SidebarData } from "./data";

/** Typing goes on for a moment before the servers are asked. */
const PAUSE = 200;
const DAY = 86_400_000;

/** For a row that left before it was ever drawn: it has no part, so nothing of it shows. */
const LEFT: SidebarRow = { kind: "thread", depth: 0 };

/** Each project by its key. A change of one, such as its picture, redraws only what shows it. */
function projectsByKey() {
  const known = new Map<string, Signal<SidebarProject | undefined>>();
  const same = (a: SidebarProject | undefined, b: SidebarProject | undefined) => JSON.stringify(a) === JSON.stringify(b);
  const of = (key: string) => {
    let project = known.get(key);
    if (!project) known.set(key, (project = signal<SidebarProject | undefined>(undefined, { equals: same })));
    return project;
  };
  const take = () =>
    batch(() => {
      const next = new Map(Sidebar.projects().map((project) => [project.key, project]));
      for (const key of new Set([...known.keys(), ...next.keys()])) of(key).set(next.get(key));
    });
  take();
  Sidebar.onProjects(take);
  return (key: string) => of(key)();
}

export function liveSidebar(): SidebarData {
  const list = liveList(Sidebar);
  const summary = liveValue({ now: Sidebar.summary, onChange: Sidebar.onSummary });
  const projects = liveValue({ now: Sidebar.projects, onChange: Sidebar.onProjects });
  const byKey = projectsByKey();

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
    summary,
    projects,
    project: byKey,
    lookForPicture: (project) => void Sidebar.lookForPicture(project),
    pictureFailed: Sidebar.pictureFailed,
    setOptions: Sidebar.setOptions,
    menu: Sidebar.menu,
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
    places: ({ server, thread }) => Sidebar.places(server, thread),
    moveAway: ({ server, thread }, environment, project) => Sidebar.moveAway(server, thread, environment, project),
    becomeProject: ({ server, thread }) => Sidebar.becomeProject(server, thread),
  };
}
