// The pages opened for each project, on this device.
import { untracked } from "nsh";
import { Browser } from "vanish-native";
import { remembered } from "../../shell/api";

export interface Visit {
  url: string;
  /** Two addresses of one place have the same. */
  key: string;
  label: string;
  title: string;
  at: number;
}

const PER_PROJECT = 50;
const PROJECTS = 20;

const history = remembered<{ projects: Record<string, readonly Visit[]> }>("vanish.browser-history", "the browser's history", { projects: {} });

export const visits = (project: string): readonly Visit[] => history.now().projects[project] ?? [];

function change(project: string, next: (visits: readonly Visit[]) => readonly Visit[]) {
  const { [project]: before = [], ...others } = untracked(history.now).projects;
  // The project changed last is the last one; the oldest go.
  const rest = Object.entries(others).slice(1 - PROJECTS);
  history.change({ projects: Object.fromEntries([...rest, [project, next(before)]]) });
}

/** Puts a page first. Without a title it keeps the one it had. */
export function visited(project: string, url: string, title: string) {
  const visit = Browser.visit(url);
  if (!visit) return;
  change(project, (visits) => {
    const known = visits.find((item) => item.key === visit.key);
    const now = { url: known?.url ?? visit.url, key: visit.key, label: visit.label, title: title || known?.title || "", at: Date.now() };
    return [now, ...visits.filter((item) => item.key !== visit.key)].slice(0, PER_PROJECT);
  });
}

export const forget = (project: string, key: string) => change(project, (visits) => visits.filter((item) => item.key !== key));
