// The order of the projects and of the workspaces in one, once the user moves one.
import { untracked } from "nsh";
import { setSetting, setting } from "../../shell/api";
import { toast } from "../../ui";
import { sidebarData } from "./data";
import { rowsWillMove } from "./motion";
import { setView, viewed } from "./state";

/** The order after a folder moved past the next one above or below it; null where it cannot go. */
export function neighbor(key: string, by: 1 | -1): string[] | null {
  const data = sidebarData();
  const folders = data.keys().filter((other) => data.row(other).folder);
  const next = folders[folders.indexOf(key) + by];
  return next === undefined ? null : data.dropProject(key, next, by === 1);
}

/** Lists the projects in this order from now on. */
export function arrange(manualOrder: string[]) {
  const before = untracked(() => setting("sidebarProjectSortOrder"));
  rowsWillMove();
  setView({ manualOrder });
  if (before === "manual") return;
  setSetting("sidebarProjectSortOrder", "manual");
  toast({
    id: "project-order",
    title: "Projects keep your order now",
    description: "They no longer sort by themselves.",
    actions: [{ label: "Sort again", onPress: () => setSetting("sidebarProjectSortOrder", before) }],
  });
}

/** The order after a workspace moved past the next one above or below it that it can change places with. */
export function workspaceNeighbor(key: string, by: 1 | -1): string[] | null {
  const data = sidebarData();
  const project = data.row(key).workspace?.project;
  const beside = data.keys().filter((other) => data.row(other).workspace?.project === project);
  for (let at = beside.indexOf(key) + by; at >= 0 && at < beside.length; at += by) {
    const order = data.dropWorkspace(key, beside[at]!, by === 1);
    if (order) return order;
  }
  return null;
}

/** Lists the workspaces in this order from now on. New ones stand above them. */
export function arrangeWorkspaces(workspaceOrder: string[]) {
  rowsWillMove();
  setView({ workspaceOrder });
}

/** The workspaces of a project that someone moved. */
export function moved(project: string): string[] {
  const data = sidebarData();
  const listed = data.keys().flatMap((key) => data.row(key).workspace ?? []);
  const own = listed.filter((workspace) => workspace.project === project).map((workspace) => workspace.workspace);
  return viewed("workspaceOrder").filter((workspace) => own.includes(workspace));
}
