// vanish:// links. Anyone can make one, so nothing but these shapes opens anything,
// and opening only ever navigates. `prompt-links.ts` opens those that carry a text.
import { hasSettingsPage, settingsPages, type Route, type SettingsPage } from "./navigation";

const id = /^[A-Za-z0-9_.-]{1,128}$/;

export function parseLink(url: string): Route | null {
  const match = /^vanish:\/\/([a-z-]+)((?:\/[^/?#]+)*)\/?$/.exec(url);
  if (!match) return null;
  const [, host, rest] = match;
  const parts = rest!.split("/").filter(Boolean);
  if (!parts.every((part) => id.test(part))) return null;
  switch (host) {
    case "home":
    case "workflows":
    case "usage":
      return parts.length === 0 ? { name: host } : null;
    case "thread":
      return parts.length === 2 ? { name: "chat", chat: { server: parts[0]!, thread: parts[1]! } } : null;
    case "settings": {
      const page = (parts[0] ?? "general") as SettingsPage;
      return parts.length <= 1 && settingsPages.includes(page) && hasSettingsPage(page) ? { name: "settings", page } : null;
    }
    default:
      return null;
  }
}
