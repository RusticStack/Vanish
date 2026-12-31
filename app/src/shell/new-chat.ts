// A new chat has its id before its first message: the panels, terminals and browser tabs opened
// beside it belong to that id, so nothing has to move when it is sent.
import { signal, untracked, type Signal } from "nsh";
import { NewChats } from "vanish-native";
import type { ChatRef } from "./client";

interface Place {
  server: string;
  projectId: string | null;
}

const ids = new Map<string, Signal<string>>();
const keyOf = (server: string, project: string | null) => `${server}/${project ?? ""}`;

function entry({ server, projectId }: Place) {
  const key = keyOf(server, projectId);
  let id = ids.get(key);
  if (!id) ids.set(key, (id = signal(NewChats.id(server, projectId))));
  return id;
}

/** The chat that the unsent one of a project will be. Reactive. */
export const newChat = (place: Place): ChatRef => ({ server: place.server, thread: entry(place)() });

/** The unsent chat goes to another project of its server, or is set aside. What is open beside it stays with it, and
 *  the next one begins in its old place. */
export async function moveNewChatId(server: string, from: string | null, to: string | null) {
  const key = keyOf(server, from);
  const moved = await NewChats.handOver(server, from, to, ids.has(key));
  // Publish in the same batch that retires the old draft.
  return () => {
    if (moved.source) ids.get(key)?.set(moved.source);
    else if (from?.includes("#")) ids.delete(key);
    else if (ids.has(key)) nextNewChat({ server, projectId: from });
    if (moved.destination) ids.get(keyOf(server, to))?.set(moved.destination);
  };
}

export async function retireNewChatId({ server, projectId }: Place) {
  if (!projectId?.includes("#")) return;
  await NewChats.retire(server, projectId);
  ids.delete(keyOf(server, projectId));
}

let ownsTerminal: (key: string) => Promise<boolean> = async () => false;
export const provideDraftTerminals = (owns: typeof ownsTerminal) => { ownsTerminal = owns; };

export async function hasNewChatTools({ server, projectId }: Place, panels: (key: string) => Promise<boolean>) {
  const thread = NewChats.known(server, projectId);
  if (!thread) return false;
  const key = `${server}/${thread}`;
  return await panels(key) || await ownsTerminal(key);
}

/** The new chat of a project was sent: the next one begins. Call it in one batch with what opens the sent one. */
export const nextNewChat = (place: Place) => untracked(() => ids.get(keyOf(place.server, place.projectId)))?.set(NewChats.id(place.server, place.projectId));
