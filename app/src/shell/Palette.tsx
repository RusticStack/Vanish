// The command palette: commands, new threads, threads, projects and settings pages.
import { computed, signal, untracked } from "nsh";
import { CommandPalette, type PaletteItem } from "../ui";
import { command, listedCommands, runCommand } from "./commands";
import { shortcutFor } from "./keys/engine";
import { navigate } from "./navigation";
import { foundAnywhere, foundItems, foundProjects, openFound, recentThreads, searchMessages } from "./search";
import { settingsNav } from "./settings-nav";

export type PalettePage = "root" | "new-thread";

const page = signal<PalettePage | null>(null);
// What is typed; a new page and a new opening begin empty.
const query = signal("");

function show(at: PalettePage | null) {
  query.set("");
  page.set(at);
}
export const openPalette = (at: PalettePage = "root") => show(at);
export const closePalette = () => show(null);
export const togglePalette = () => show(untracked(page) === null ? "root" : null);

// Commands the palette words itself, or that make no sense from inside it.
const hidden = new Set(["chat.new", "chat.newLocal", "commandPalette.toggle"]);

function actions(): PaletteItem[] {
  const group = "Actions";
  const here = command("chat.newLocal");
  return [
    ...(here ? [{ id: "command:chat.newLocal", label: here.title!, icon: "square-pen" as const, keys: shortcutFor("chat.newLocal"), group }] : []),
    { id: "page:new-thread", label: "New thread in…", icon: "square-pen", more: true, group },
    ...listedCommands()
      .filter((found) => !hidden.has(found.id))
      .map((found) => ({ id: `command:${found.id}`, label: found.title!, icon: found.icon, keywords: found.keywords, keys: shortcutFor(found.id), group })),
  ];
}

const settings = (): PaletteItem[] =>
  settingsNav.flatMap((group) =>
    group.items.map((item) => ({ id: `settings:${item.page}`, label: item.label, detail: "Settings", icon: item.icon, group: "Settings" })),
  );

const items = computed<PaletteItem[]>(() => {
  const at = page();
  const words = query();
  if (at === null) return [];
  if (at === "new-thread") return foundProjects(words, "New thread in", "draft");
  // ">" asks for things to do alone.
  if (words.startsWith(">")) return foundItems(words.slice(1), actions());
  if (words.trim() === "") return [...actions(), ...recentThreads()];
  return foundAnywhere(words, actions(), settings());
});

function choose(id: string) {
  const colon = id.indexOf(":");
  const kind = id.slice(0, colon);
  const rest = id.slice(colon + 1);
  if (kind === "page") return openPalette(rest as PalettePage);
  closePalette();
  if (kind === "command") return void runCommand(rest);
  if (kind === "settings") return navigate({ name: "settings", page: rest as never });
  openFound(id);
}

export function Palette() {
  const searching = searchMessages(() => (page() !== "root" ? null : query().startsWith(">") ? "" : query()));
  return (
    <CommandPalette
      open={page() !== null}
      items={items()}
      query={query()}
      onQueryChange={query.set}
      searching={page() !== null && searching()}
      placeholder={page() === "new-thread" ? "Choose a project…" : "Search commands, projects, and threads…"}
      onSelect={choose}
      onClose={closePalette}
    />
  );
}
