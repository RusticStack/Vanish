// Scheduled tasks for the areas that show them beside something else, such as a chat.
import { signal, untracked } from "nsh";
import { attempt, navigate } from "../../../shell/api";
import { scope, setScope } from "../scope";
import { serverValue } from "../servers";
import { settingsData } from "../source";

/** The task whose form the page opens as soon as it has the server's list. */
export const wanted = signal<{ server: string; id: string } | null>(null);

function open(server: string, id: string | null) {
  const { server: chosen, project } = untracked(scope);
  if (project || (chosen && chosen !== server)) setScope({ server });
  wanted.set(id === null ? null : { server, id });
  navigate({ name: "settings", page: "scheduled" });
}

/** Opens the page of the scheduled tasks. */
export const openSchedules = (server: string) => open(server, null);

/** Opens the page with the form of a task. */
export const editSchedule = (server: string, id: string) => open(server, id);

/** The tasks of a server; null until they are read. */
export const schedules = (server: () => string) => serverValue(settingsData().Tasks, server);

/** Runs a task now, whatever its schedule says. A failure is told in a notice. */
export const runSchedule = (server: string, id: string) => attempt("Could not start the task", settingsData().Tasks.run(server, id));

/** Pauses a task, or lets it run again. A failure is told in a notice. */
export const setSchedulePaused = (server: string, id: string, paused: boolean) =>
  attempt("Could not change the task", settingsData().Tasks.setEnabled(server, id, !paused));
