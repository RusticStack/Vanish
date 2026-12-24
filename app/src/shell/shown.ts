// What the main area shows: a chat, a new chat, or nothing to write to yet.
import { computed } from "nsh";
import type { Target } from "./chat-pane";
import { client, findThread, sameChat } from "./client";
import { route } from "./navigation";
import { hasNoProjects } from "./projects";

/** What a chat or draft route shows: the draft of `home` is in the first project. It changes
 *  only with what it names, not with every change of the thread. */
export const chatTarget = computed<Target | null>(() => {
  const at = route();
  if (at.name === "chat") return { chat: at.chat, server: at.chat.server, projectId: findThread(at.chat)?.projectId ?? null };
  if (at.name === "draft") return { chat: null, server: at.server, projectId: at.projectId };
  if (at.name !== "home") return null;
  const project = client().projects()[0];
  return { chat: null, server: project?.server ?? client().connections()[0]?.server ?? "local", projectId: project?.id ?? null };
}, { equals: (a, b) => a === b || (a !== null && b !== null && sameChat(a.chat, b.chat) && a.server === b.server && a.projectId === b.projectId) });

/** Nothing to write to yet; a chat without a project has a route of its own. */
export const bare = computed(() => route().name === "home" && hasNoProjects());
