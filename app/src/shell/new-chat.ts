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

function entry({ server, projectId }: Place) {
  const key = `${server}/${projectId ?? ""}`;
  let id = ids.get(key);
  if (!id) ids.set(key, (id = signal(NewChats.id(server, projectId))));
  return id;
}

/** The chat that the unsent one of a project will be. Reactive. */
export const newChat = (place: Place): ChatRef => ({ server: place.server, thread: entry(place)() });

/** The new chat of a project was sent: the next one begins. Call it in one batch with what opens the sent one. */
export const nextNewChat = (place: Place) => untracked(() => entry(place)).set(NewChats.id(place.server, place.projectId));
