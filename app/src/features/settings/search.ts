// Search over every setting: each word has to occur, titles count most.
import { hasSettingsPage, settingsLabel } from "../../shell/api";
import { catalogue } from "./catalogue";
import { places, type Place } from "./catalogue/pages";
import { namesCommand } from "./keybindings/search";

interface Entry {
  place: Place;
  title: string;
  all: string;
}

const plain = (text: string) => text.toLowerCase().normalize("NFKD").replace(/[\u0300-\u036f]/g, "");

let index: Entry[] | null = null;

function entries(): Entry[] {
  const rows: Place[] = catalogue.flatMap(({ page, sections }) =>
    sections.flatMap((section) => section.entries.map(({ id, title, terms }) => ({ page, id, title, terms: `${terms ?? ""} ${section.title}` }))),
  );
  return [...rows, ...places.filter((place) => hasSettingsPage(place.page))].map((place) => {
    const title = plain(place.title);
    return { place, title, all: `${title} ${plain(settingsLabel(place.page))} ${plain(place.terms ?? "")}` };
  });
}

function rank(entry: Entry, phrase: string, words: readonly string[]): number {
  if (entry.title === phrase) return 5;
  if (entry.title.startsWith(phrase)) return 4;
  if (entry.title.includes(phrase)) return 3;
  if (words.every((word) => entry.title.includes(word))) return 2;
  return entry.all.includes(phrase) ? 1 : 0;
}

/** The places that match, best first; in the order of the pages where they match alike. */
export function searchSettings(query: string): Place[] {
  const phrase = plain(query).trim().replace(/\s+/g, " ");
  if (!phrase) return [];
  const words = phrase.split(" ");
  index ??= entries();
  const found = index
    .filter((entry) => words.every((word) => entry.all.includes(word)))
    .map((entry) => ({ entry, rank: rank(entry, phrase, words) }))
    .sort((a, b) => b.rank - a.rank)
    .map(({ entry }) => entry.place);
  if (hasSettingsPage("keybindings") && namesCommand(words)) found.push({ page: "keybindings", title: `Shortcuts for “${query.trim()}”`, search: phrase });
  return found;
}
