// Leads to one setting: opens its page, scrolls to its row and points it out.
import { signal, untracked } from "nsh";
import { navigate, type SettingsPage } from "../../shell/api";

export const revealed = signal<string | null>(null);
let timer: number | null = null;

export function reveal(page: SettingsPage, id: string) {
  navigate({ name: "settings", page });
  if (timer !== null) clearTimeout(timer);
  // The same row again: it has to see a change.
  if (untracked(revealed) === id) revealed.set(null);
  revealed.set(id);
  timer = setTimeout(() => {
    timer = null;
    revealed.set(null);
  }, 1600);
}
