// The command palette: commands, new threads, threads, projects and settings.
import { batch, computed, signal, untracked } from "nsh";
import { CommandPalette, type PaletteItem } from "../ui";
import { command, listedCommands, runCommand } from "./commands";
import { shortcutFor } from "./keys/engine";
import { navigate, type SettingsPage } from "./navigation";
import { foundAnywhere, foundItems, foundProjects, openFound, recentThreads, searchMessages } from "./search";
import { settingsLabel, settingsNav } from "./settings-nav";
import { reveal, searchSettings } from "./settings-search";

/** A page with things to choose from, for a command that needs an answer. */
export interface PaletteChoices {
  placeholder: string;
  /** Reactive. What is typed filters them. */
  items: () => readonly PaletteItem[];
  choose: (id: string) => void;
}

type Page = "root" | "new-thread" | PaletteChoices;

const page = signal<Page | null>(null);
/** Escape leads back to the first page. */
const back = signal(false);
// What is typed; a new page and a new opening begin empty.
const query = signal("");
// While a line of the first page is carried out.
let choosing = false;

const show = (at: Page | null) =>
  batch(() => {
    back.set(at !== null && at !== "root" && (choosing || untracked(page) !== null));
    query.set("");
    page.set(at);
  });
export const openPalette = (at: "root" | "new-thread" = "root") => show(at);
export const openChoices = (choices: PaletteChoices) => show(choices);
export const closePalette = () => show(null);
export const togglePalette = () => show(untracked(page) === null ? "root" : null);

// Commands the palette words itself, or that make no sense from inside it.
const hidden = new Set(["chat.new", "chat.newLocal", "commandPalette.toggle"]);

const commandItem = (id: string, group: string, words: Partial<PaletteItem> = {}): PaletteItem[] => {
  const found = command(id);
  return found?.title ? [{ id: `command:${id}`, label: found.title, icon: found.icon, keywords: found.keywords, keys: shortcutFor(id), group, ...words }] : [];
};

function actions(): PaletteItem[] {
  const group = "Actions";
  return [
    ...commandItem("chat.newLocal", group, { icon: "square-pen" }),
    { id: "page:new-thread", label: "New thread in…", icon: "square-pen", more: true, group },
    ...listedCommands()
      .filter((found) => !hidden.has(found.id))
      .flatMap((found) => commandItem(found.id, group)),
  ];
}

const matching = (words: string, items: readonly PaletteItem[]) => (words.trim() === "" ? [...items] : foundItems(words, items));

const newThreadIn = (words: string): PaletteItem[] => [
  ...foundProjects(words, "New thread in", "draft"),
  ...matching(words, [...commandItem("chat.newWithoutProject", "Elsewhere", { label: "No project", icon: "message-square" }), ...commandItem("project.add", "Elsewhere")]),
];

// Next to its page, a setting has a line of its own.
const MOST_SETTINGS = 20;
const icons = new Map(settingsNav.flatMap((group) => group.items).map((item) => [item.page, item.icon]));

function foundSettings(words: string): PaletteItem[] {
  const group = "Settings";
  const pages = foundItems(words, settingsNav.flatMap((heading) => heading.items.map((item) => ({ id: `settings:${item.page}`, label: item.label, detail: group, icon: item.icon, group }))));
  const single = searchSettings(words).flatMap((place) =>
    place.id ? [{ id: `setting:${place.page}/${place.id}`, label: place.title, detail: `Settings · ${settingsLabel(place.page)}`, icon: icons.get(place.page) ?? ("settings" as const), group }] : [],
  );
  return [...pages, ...single].slice(0, MOST_SETTINGS);
}

const items = computed<PaletteItem[]>(() => {
  const at = page();
  const words = query();
  if (at === null) return [];
  if (at === "new-thread") return newThreadIn(words);
  if (at !== "root") return matching(words, at.items());
  // ">" asks for things to do alone.
  if (words.startsWith(">")) return foundItems(words.slice(1), actions());
  if (words.trim() === "") return [...actions(), ...recentThreads()];
  return foundAnywhere(words, actions(), foundSettings(words));
});

function choose(id: string) {
  const at = untracked(page);
  if (at !== null && typeof at === "object") {
    closePalette();
    return at.choose(id);
  }
  const colon = id.indexOf(":");
  const kind = id.slice(0, colon);
  const rest = id.slice(colon + 1);
  if (kind === "page") return openPalette("new-thread");
  batch(() => {
    closePalette();
    if (kind === "command") {
      choosing = at === "root";
      try {
        runCommand(rest);
      } finally {
        choosing = false;
      }
    } else if (kind === "settings") navigate({ name: "settings", page: rest as SettingsPage });
    else if (kind === "setting") {
      const slash = rest.indexOf("/");
      reveal(rest.slice(0, slash) as SettingsPage, rest.slice(slash + 1));
    } else openFound(id);
  });
}

function placeholder() {
  const at = page();
  if (at === "new-thread") return "Choose a project…";
  return at === null || at === "root" ? "Search commands, projects, threads, and settings…" : at.placeholder;
}

export function Palette() {
  const searching = searchMessages(() => (page() !== "root" ? null : query().startsWith(">") ? "" : query()));
  return (
    <CommandPalette
      open={page() !== null}
      items={items()}
      query={query()}
      onQueryChange={query.set}
      searching={page() === "root" && searching()}
      placeholder={placeholder()}
      onSelect={choose}
      onClose={closePalette}
      onBack={back() ? () => openPalette() : undefined}
    />
  );
}
