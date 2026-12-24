// The settings pages in the web app's order, minus "Sharing & access".
import type { IconName } from "../ui";
import { onPhone } from "../ui/form";
import { hasSettingsPage, type SettingsPage } from "./navigation";

export interface SettingsNavItem {
  page: SettingsPage;
  label: string;
  icon: IconName;
}

const pages: readonly { heading: string; items: readonly SettingsNavItem[] }[] = [
  {
    heading: "Preferences",
    items: [
      { page: "general", label: "General", icon: "settings-2" },
      { page: "appearance", label: "Appearance", icon: "palette" },
      { page: "notifications", label: "Notifications", icon: "bell" },
      { page: "chat", label: "Chat", icon: "message-square-text" },
      { page: "diffs", label: "Diffs", icon: "file-diff" },
      { page: "keybindings", label: "Keybindings", icon: "keyboard" },
      { page: "snapshots", label: "SnapShots", icon: "camera" },
    ],
  },
  {
    heading: "Agents",
    items: [
      { page: "providers", label: "Providers", icon: "bot" },
      { page: "tools", label: "Tools", icon: "plug" },
      { page: "threads", label: "Threads", icon: "messages-square" },
      { page: "browser", label: "Browser", icon: "globe" },
      { page: "devices", label: "Devices", icon: "smartphone" },
      { page: "scheduled", label: "Scheduled tasks", icon: "calendar-clock" },
    ],
  },
  {
    heading: "Code",
    items: [
      { page: "projects", label: "Projects", icon: "panels-top-left" },
      { page: "source-control", label: "Source control", icon: "git-branch" },
      { page: "worktrees", label: "Worktrees", icon: "folder-tree" },
    ],
  },
  {
    heading: "Connections",
    items: [
      { page: "connections", label: onPhone() ? "Computers" : "Environments", icon: "server" },
      { page: "orca", label: "Import", icon: "folder-input" },
      { page: "secrets", label: "Secrets", icon: "key-round" },
    ],
  },
  {
    heading: "More",
    items: [
      { page: "maintenance", label: "Maintenance", icon: "wrench" },
      { page: "labs", label: "Labs", icon: "flask-conical" },
      { page: "about", label: "About", icon: "info" },
      { page: "archive", label: "Archive", icon: "archive" },
    ],
  },
];

export const settingsNav = pages.map(({ heading, items }) => ({ heading, items: items.filter((item) => hasSettingsPage(item.page)) }));

/** Pages without an entry of their own, and the entry that leads to them. */
export const settingsDetails: Partial<Record<SettingsPage, { label: string; parent: SettingsPage }>> = {
  diagnostics: { label: "Diagnostics", parent: "maintenance" },
  licenses: { label: "Open source licenses", parent: "about" },
};

export const settingsLabel = (page: SettingsPage) =>
  settingsDetails[page]?.label ?? pages.flatMap((group) => group.items).find((item) => item.page === page)!.label;
