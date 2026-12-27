// The name of the main window: the taskbar, Alt+Tab and screen readers say it.
import { computed, effect } from "nsh";
import { currentWindow } from "nsh/desktop";
import { findProject, findThread, type Thread } from "./client";
import { route } from "./navigation";
import { setting } from "./settings";

const APP = "Vanish";

export function doing(thread: Thread): string | null {
  if (thread.attention === "approval") return "Needs approval";
  if (thread.attention === "question") return "Needs your input";
  return thread.status === "running" ? "Working" : null;
}

function titleNow(): string {
  const at = route();
  const thread = at.name === "chat" ? findThread(at.chat) : undefined;
  const name = thread?.title.trim();
  if (!thread || !name) return APP;
  const project = findProject(thread.server, thread.projectId)?.title.trim();
  if (!setting("screenReaderWindowTitle")) return project ? `${project} / ${name}` : name;
  // A screen reader starts at the front, so what matters most comes first.
  const status = doing(thread);
  return `${status ? `${status}: ` : ""}${name}${project ? ` - ${project}` : ""}`;
}

/** Call once as the shell starts. */
export function useWindowTitle() {
  const window = currentWindow();
  const title = computed(titleNow);
  effect(() => window.set({ title: title() }));
}
