// Where the things a run names are looked at.
import type { WorkflowAgent, WorkflowReference } from "vanish-native";
import { navigate } from "../../shell/api";
import { openWebLink } from "../../shell/browser";

/** Opens a page that something on `server` named. */
export async function openWeb(url: string, server: string) {
  if (/^https?:/i.test(url)) await openWebLink(url, undefined, server);
}

/** The chat of an agent, on the server it works on. */
export const agentChat = (server: string, agent: WorkflowAgent) => ({ server: agent.environment ?? server, thread: agent.thread });
export const openAgent = (server: string, agent: WorkflowAgent) => navigate({ name: "chat", chat: agentChat(server, agent) });

export const canOpen = (reference: WorkflowReference) => Boolean(reference.thread ?? reference.url);

export function openReference(server: string, reference: WorkflowReference) {
  if (reference.thread) navigate({ name: "chat", chat: { server, thread: reference.thread } });
  else if (reference.url) void openWeb(reference.url, server);
}
