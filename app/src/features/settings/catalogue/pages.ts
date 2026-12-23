// Rows the search finds on pages that are not drawn from the catalogue. `id` is the row to point out.
import type { SettingsPage } from "../../../shell/api";

export interface Place {
  page: SettingsPage;
  id?: string;
  title: string;
  terms?: string;
}

export const places: readonly Place[] = [
  { page: "keybindings", title: "Keybindings", terms: "keyboard shortcuts hotkeys keys commands rebind" },
  { page: "snapshots", title: "SnapShots", terms: "screenshot capture window screen shortcut" },
  { page: "providers", title: "Providers", terms: "accounts claude codex antigravity sign in login subscription models usage limits" },
  { page: "tools", id: "mcp-servers", title: "MCP servers", terms: "model context protocol tools connectors plugins integration" },
  { page: "tools", id: "agent-mcp-servers", title: "MCP servers of the agents", terms: "claude codex project own configuration" },
  { page: "tools", id: "skills", title: "Skills", terms: "slash commands instructions enable disable" },
  { page: "browser", title: "Browser", terms: "preview web page automation" },
  { page: "scheduled", title: "Scheduled tasks", terms: "cron automation repeat timer recurring" },
  { page: "projects", id: "projects", title: "Projects", terms: "folders repositories workspace name icon rename remove" },
  { page: "projects", id: "project-actions", title: "Project actions", terms: "scripts commands run setup worktree" },
  { page: "source-control", id: "github", title: "GitHub", terms: "gh cli account sign in login pull requests" },
  { page: "connections", title: "Environments", terms: "servers remote ssh machines computers connect" },
  { page: "orca", title: "Move from Orca", terms: "import accounts projects worktrees" },
  { page: "secrets", title: "Secrets", terms: "password manager 1password bitwarden keys tokens variables" },
  { page: "diagnostics", id: "processes", title: "Processes", terms: "cpu memory resources running kill stop monitor" },
  { page: "diagnostics", id: "logs", title: "Logs", terms: "traces failures errors history spans" },
  { page: "diagnostics", id: "telemetry-export", title: "Telemetry export", terms: "opentelemetry otlp endpoint metrics traces" },
  { page: "about", title: "Version", terms: "about build number update" },
  { page: "licenses", title: "Open source licenses", terms: "copyright notices third party" },
  { page: "archive", title: "Archived threads", terms: "restore unarchive old deleted hidden" },
];
