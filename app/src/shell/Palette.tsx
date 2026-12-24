// The command palette: commands, new threads, threads and settings pages.
import { computed, signal, untracked } from "nsh";
import { CommandPalette, type PaletteItem } from "../ui";
import { client } from "./client";
import { command, listedCommands, runCommand } from "./commands";
import { shortcutFor } from "./keys/engine";
import { navigate } from "./navigation";
import { settingsNav } from "./settings-nav";

export type PalettePage = "root" | "new-thread";

const page = signal<PalettePage | null>(null);

export const openPalette = (at: PalettePage = "root") => page.set(at);
export const closePalette = () => page.set(null);
export const togglePalette = () => page.set(untracked(page) === null ? "root" : null);

// Commands the palette words itself, or that make no sense from inside it.
const hidden = new Set(["chat.new", "chat.newLocal", "commandPalette.toggle"]);

function projectItems(group: string): PaletteItem[] {
  return client()
    .projects()
    .map((project) => ({
      id: `project:${project.server}/${project.id}`,
      label: `New thread in ${project.title}`,
      detail: project.path,
      icon: "square-pen" as const,
      group,
    }));
}

const items = computed<PaletteItem[]>(() => {
  if (page() === null) return [];
  if (page() === "new-thread") return projectItems("New thread in");
  const actions: PaletteItem[] = [];
  if (command("chat.newLocal")) {
    actions.push({ id: "command:chat.newLocal", label: command("chat.newLocal")!.title!, icon: "square-pen", keys: shortcutFor("chat.newLocal"), group: "Actions" });
  }
  actions.push({ id: "page:new-thread", label: "New thread in…", icon: "square-pen", more: true, group: "Actions" });
  for (const found of listedCommands()) {
    if (hidden.has(found.id)) continue;
    actions.push({ id: `command:${found.id}`, label: found.title!, icon: found.icon, keywords: found.keywords, keys: shortcutFor(found.id), group: "Actions" });
  }
  const projects = new Map(client().projects().map((project) => [`${project.server}/${project.id}`, project.title]));
  const threads = client()
    .threads.keys()
    .map((key) => {
      const thread = client().threads.row(key);
      return {
        id: `thread:${key}`,
        label: thread.title,
        detail: projects.get(`${thread.server}/${thread.projectId}`),
        icon: "message-square" as const,
        group: "Threads",
      };
    });
  const settings = settingsNav.flatMap((group) =>
    group.items.map((item) => ({ id: `settings:${item.page}`, label: item.label, detail: "Settings", icon: item.icon, group: "Settings" })),
  );
  return [...actions, ...threads, ...settings];
});

function choose(id: string) {
  const colon = id.indexOf(":");
  const kind = id.slice(0, colon);
  const rest = id.slice(colon + 1);
  if (kind === "page") return page.set(rest as PalettePage);
  closePalette();
  if (kind === "command") return void runCommand(rest);
  if (kind === "settings") return navigate({ name: "settings", page: rest as never });
  if (kind === "thread") {
    const thread = client().threads.find(rest);
    if (thread) navigate({ name: "chat", chat: { server: thread.server, thread: thread.id } });
    return;
  }
  const project = client().projects().find((item) => `${item.server}/${item.id}` === rest);
  if (project) navigate({ name: "draft", server: project.server, projectId: project.id });
}

export function Palette() {
  return (
    <CommandPalette
      open={page() !== null}
      items={items()}
      placeholder={page() === "new-thread" ? "Choose a project…" : "Search commands, projects, and threads…"}
      onSelect={choose}
      onClose={closePalette}
    />
  );
}
