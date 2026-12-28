// Which other servers are getting this app's version. Every place with the button shows the same.
import { signal, untracked } from "nsh";

const updating = signal<ReadonlySet<string>>(new Set());

export const isUpdating = (server: string) => updating().has(server);

export async function whileUpdating(server: string, update: () => Promise<unknown>) {
  if (untracked(updating).has(server)) return;
  updating.update((servers) => new Set(servers).add(server));
  try {
    await update();
  } finally {
    updating.update((servers) => new Set([...servers].filter((one) => one !== server)));
  }
}
