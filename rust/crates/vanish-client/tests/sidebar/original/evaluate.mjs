// Prints random cases, one a line: servers and choices, and what the original makes of them.
// Arguments: the first seed and how many.
import "~/i18n/initializeI18n.ts";
import { buildCommandPaletteProjectMetadata } from "~/components/CommandPalette.logic.ts";
import { sidebarMarkerId } from "~/components/Sidebar.logic.ts";
import { formatShortTimestamp } from "~/timestampFormat.ts";
import { derivePhysicalProjectKey, pickableProjectGroups } from "runtime/state/projectGrouping.ts";
import { resolveCustomSnooze, resolveSnoozePresets, snoozeWakeLabel } from "runtime/state/threadSettled.ts";
import { INDEFINITE_SNOOZE_UNTIL } from "@t3tools/contracts";
import { foldSearchQuery, rankSearchItems, scoreSearchTerms } from "@t3tools/shared/paletteSearch";
import { dragItems, dragOver, makeDrops, menuOf, nextAfter, searchIn } from "./actions.mjs";
import { chance } from "./chance.mjs";
import { listOf, outlinesOf, sectionsOf } from "./list.mjs";
import { keyOf, makeView, setClock } from "./view.mjs";
import { GROUPS, makeWorld, titleOf } from "./world.mjs";

const MINUTE = 60_000;
const DAY = 24 * 60 * MINUTE;
const START = Date.UTC(2027, 0, 15, 8);
const MODES = ["repository", "repository_path", "separate"];
const ORDERS = ["updated", "created", "manual"];

function makeOptions(random, now, servers) {
  const refs = servers.flatMap((server) => server.threads.map((thread) => [server.key, thread.id]));
  const open = refs.length > 0 && random.is(65) ? random.pick(refs) : null;
  const drafts = Array.from({ length: random.is(25) ? random.between(1, 3) : 0 }, (_, at) => {
    const server = random.pick(servers);
    const project = random.is(75) && server.projects.length > 0 ? random.pick(server.projects).id : null;
    return {
      key: `d${at}`,
      server: server.key,
      project,
      preview: titleOf(random),
      createdAt: now - random.between(0, 9) * MINUTE,
    };
  });
  return {
    now,
    open: open && { server: open[0], thread: open[1] },
    scope: [],
    hiddenServers: servers.length > 1 ? random.some(servers, 15).map((server) => server.key) : [],
    workingOpen: random.is(70),
    snoozedOpen: random.is(55),
    settledOpen: random.is(60),
    settledShown: random.between(1, 12),
    toggledGroups: random.some(
      GROUPS.flatMap(({ id }) => [id, `snoozed:${id}`, `settled:${id}`, `working:${id}`]),
      35,
    ),
    folders: random.is(35)
      ? { order: random.pick(ORDERS), manual: [], collapsed: [], shownAll: [], twoLines: random.is(40) }
      : null,
    workingShelf: random.is(65),
    grouping: { mode: random.weighted([[60, MODES[0]], [20, MODES[1]], [20, MODES[2]]]), overrides: {} },
    drafts,
    openDraft: drafts.length > 0 && open === null ? drafts[0].key : null,
    projectOrder: random.pick(ORDERS),
    manual: [],
  };
}

/** The choices that name projects, which only a first look at the servers tells. */
function chooseProjects(random, servers, options) {
  const first = makeView(servers, options);
  for (const project of random.some(first.projects, 12)) {
    options.grouping.overrides[derivePhysicalProjectKey(project)] = random.pick(MODES);
  }
  const { groups } = makeView(servers, options);
  const keys = groups.map((group) => group.projectKey);
  const shuffled = () =>
    keys
      .map((key) => [random.below(1000), key])
      .toSorted(([left], [right]) => left - right)
      .map(([, key]) => key);
  options.manual = random.some(["gone", ...shuffled()], 80);
  if (random.is(25)) options.scope = random.some([...keys, "gone"], 40);
  if (options.folders !== null) {
    options.folders.manual = random.some([...shuffled(), "gone"], 80);
    options.folders.collapsed = random.some(keys, 25);
    options.folders.shownAll = random.some(keys, 25);
  }
}

function projectsOf(servers, options) {
  const view = makeView(servers, { ...options, folders: null, hiddenServers: [], scope: [] });
  const archived = view.groups.filter((group) => group.archived);
  return [...pickableProjectGroups(view.groups), ...archived].map((group) => {
    const isLead = (member) => member.environmentId === group.environmentId && member.id === group.id;
    const members = [
      ...group.memberProjects.filter(isLead),
      ...group.memberProjects.filter((member) => !isLead(member)),
    ];
    return {
      key: group.projectKey,
      title: group.displayName,
      pinned: group.pinned,
      archived: group.archived === true,
      scratch: group.isScratch === true,
      members: members.map((member) => ({
        server: member.environmentId,
        project: member.id,
        title: member.title,
        path: member.workspaceRoot,
        overrideKey: derivePhysicalProjectKey(member),
        archived: member.archivedAt != null,
      })),
    };
  });
}

function snoozeOf(random, now) {
  const settings = Array.from({ length: random.between(0, 8) }, () =>
    random.is(45)
      ? { kind: "after", minutes: random.pick([1, 15, 45, 60, 90, 180, 1440, 2880, 10_080, 43_200]) }
      : {
          kind: "at",
          day: random.pick([
            "today", "tomorrow", "monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday",
          ]),
          time: random.pick(["00:00", "08:00", "09:30", "12:00", "16:59", "17:00", "23:59"]),
        },
  );
  const is24Hours = random.is(50);
  const format = is24Hours ? "24-hour" : "12-hour";
  const date = new Date(now);
  const presets = resolveSnoozePresets(date, {
    presets: settings,
    formatTime: (time) => formatShortTimestamp(time.toISOString(), format, "en-US"),
    locale: "en-US",
  });
  const times = [
    now - MINUTE, now, now + 1, now + 59 * MINUTE, now + random.between(1, 90) * 47 * MINUTE,
    now + random.between(1, 50) * DAY, Date.parse(INDEFINITE_SNOOZE_UNTIL),
  ];
  const customs = [
    ...["1", "1.5", "1,5", " 2 ", "0", "-3", "", "soon", "1e2", "4 5", "Infinity", ".5"].map((amount) => ({
      mode: "duration",
      amount,
      unit: random.pick(["minutes", "hours", "days"]),
    })),
    ...["2027-01-15", "2027-02-29", "2028-02-29", "2027-13-01", "2029-12-31", "27-01-01"].map((day) => ({
      mode: "date",
      date: day,
      time: random.pick(["00:00", "09:30", "23:59", "24:00", "9:30"]),
    })),
  ];
  return {
    settings,
    is24Hours,
    presets: presets.map((preset) => ({
      id: preset.id,
      label: preset.label,
      when: preset.whenLabel,
      until: Date.parse(preset.snoozedUntil),
    })),
    labels: times.map((until) => [
      until,
      snoozeWakeLabel(new Date(until).toISOString(), { now: date.toISOString() }),
    ]),
    customs: customs.map((input) => {
      const until = resolveCustomSnooze(input, date);
      return [input, until === null ? null : Date.parse(until)];
    }),
  };
}

function dragsOf(random, view, sections, outlines) {
  if (view.options.folders !== null) return [];
  const items = dragItems(view, sections, outlines);
  const drop = makeDrops(view, sections, outlines, items);
  const movable = items.flatMap((item, at) => (item.kind === "marker" || item.hidden ? [] : [at]));
  if (movable.length === 0) return [];
  const drags = [];
  for (let at = 0; at < 24; at += 1) {
    const [from, to] = [random.pick(movable), random.below(items.length)];
    const drag = from === to ? null : dragOver(items, from, to);
    if (drag === null) continue;
    const over = items[to];
    drag.overId = over.kind === "marker" ? sidebarMarkerId(over.marker) : over.key;
    const { overId, ...seen } = drag;
    drags.push({ ...seen, drop: drop(drag) });
  }
  return drags;
}

function queryOf(random, servers) {
  const threads = servers.flatMap((server) => server.threads);
  const title = threads.length > 0 && random.is(70) ? random.pick(threads).title : titleOf(random);
  const words = title.split(/[ _]/).slice(0, random.between(1, 3));
  const typed = words
    .map((word) => {
      if (random.is(35)) return word.slice(0, random.between(1, word.length));
      if (word.length > 3 && random.is(15)) return word.slice(0, 2) + word.slice(3);
      return random.is(15) ? word.toUpperCase() : word;
    })
    .join(" ");
  return random.weighted([
    [72, typed],
    [6, `"${typed}"`],
    [6, random.pick(["#12", "128", "acme/app#41", "41", "pr 3", "#999", "t3/fix", "feature-12"])],
    [10, random.pick(["acme", "app", "API-server", "Desk", "server box", "docs", "laptop fix", "notes"])],
    [3, " "],
    [3, "zzzz"],
  ]);
}

/** The projects a query finds, by their places in the list. */
function findProjects(projects, servers, typed) {
  const query = foldSearchQuery(typed);
  if (query.length === 0) return projects.map((_, at) => at);
  const locations = new Map(servers.map(({ key, label }) => [key, { label }]));
  const terms = projects.map(({ title, members }) => {
    const checkouts = members.map(({ server, title, path }) => ({
      environmentId: server,
      title,
      workspaceRoot: path,
    }));
    const hidden = { projects: checkouts, locationByEnvironmentId: locations };
    return [title, ...buildCommandPaletteProjectMetadata(hidden).searchTerms];
  });
  const ranked = rankSearchItems([...terms.keys()], (at, options) =>
    scoreSearchTerms(query, terms[at], options),
  );
  return ranked.map(({ item }) => item);
}

function searchesOf(random, view, sections, projects, now) {
  return Array.from({ length: 3 }, () => {
    const typed = queryOf(random, view.servers);
    const found = view.servers.flatMap((server) =>
      random.some(server.threads, random.is(50) ? 25 : 0).map((thread) => [
        server.key,
        {
          threadId: thread.id,
          projectId: thread.projectId,
          source: random.pick(["user", "assistant"]),
          snippet: `Then ${titleOf(random)} and so on`,
          messageCreatedAt: random.is(90)
            ? new Date(now - random.between(1, 20) * 60 * MINUTE).toISOString()
            : null,
          ...(random.is(85) ? { quality: random.pick([0.5, 0.79, 0.8, 1, 1.24, 1.25, 1.5]) } : {}),
          ...(random.is(85) ? { hits: random.between(1, 30) } : {}),
        },
      ]),
    );
    const messages = { query: random.is(80) ? typed.trim() : typed.trim().slice(0, -1), found };
    return {
      typed,
      messages,
      hits: searchIn(view, sections, typed, messages),
      projects: findProjects(projects, view.servers, typed),
    };
  });
}

function makeCase(seed) {
  const random = chance(seed);
  // Few threads read better in a failure, many meet in groups and folders.
  const threads = seed % 3 === 0 ? 40 : 12;
  const now = START + random.between(0, 700 * 24 * 60) * MINUTE + random.between(0, 59_999);
  const offset = random.pick([0, 60, 120, -300, -480, 330, 540]);
  setClock(now, offset);
  const servers = makeWorld(random, now, { threads });
  const options = makeOptions(random, now, servers);
  chooseProjects(random, servers, options);
  const view = makeView(servers, options);
  const sections = sectionsOf(view);
  const outlines = outlinesOf(view, sections);
  const list = listOf(view);
  const projects = projectsOf(servers, options);
  const some = (percent) => random.some(view.threads.map(keyOf), percent);
  const parkedBeside = [[], some(20), some(60)];
  const selections = [some(8), some(30), view.threads.length > 0 ? [keyOf(random.pick(view.threads))] : []];
  return {
    seed,
    now,
    offset,
    servers,
    options,
    list,
    projects,
    after:
      view.open === null
        ? []
        : parkedBeside.map((parked) => [parked, nextAfter(view, list.rows, parked)]),
    menus: selections
      .filter((keys) => keys.length > 0)
      .map((keys) => [keys, menuOf(view, keys)]),
    drags: dragsOf(random, view, sections, outlines),
    searches: searchesOf(random, view, sections, projects, now),
    snooze: snoozeOf(random, now),
  };
}

const [first, count] = process.argv.slice(2).map(Number);
for (let seed = first; seed < first + count; seed += 1) {
  const line = `${JSON.stringify(makeCase(seed))}\n`;
  await new Promise((done) => process.stdout.write(line, done));
}
process.exit(0);
