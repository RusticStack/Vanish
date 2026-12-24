// Invented folders for the add project dialog, for tests and pictures.
import { client, findProject } from "../../shell/api";
import type { Elsewhere } from "vanish-native";
import type { Adding } from "./add-data";
import type { PullRequestSource } from "./pull-request";

const tree: Record<string, string[]> = {
  "C:/work/": ["harbor-api", "lighthouse", "orchard", "paper-lantern", "tide-tables"],
  "C:/work/lighthouse/": ["docs", "src"],
  "C:/work/orchard/": [],
};

export function fixtureAdding(): Adding {
  // Only the invented projects exist: adding goes to the one of that name, else to the first.
  const projectOf = async (path: string) => {
    const name = path.replace(/[\\/]+$/, "").split("/").pop();
    const all = client().projects();
    return (all.find((project) => project.title === name) ?? all[0]!).id;
  };
  return {
    here: () => "local",
    // What has no ending is a folder.
    folders: (paths) => paths.filter((path) => !/\.\w+$/.test(path)),
    home: () => "C:/work/",
    newProjectsFolder: () => "C:/work",
    browse: async (_server, path) => {
      const at = path.lastIndexOf("/") + 1;
      const folder = path.slice(0, at);
      const begins = path.slice(at).toLowerCase();
      const names = tree[folder];
      if (!names) return { folders: [], up: "C:/work/", missing: !path.endsWith("/src/") };
      const found = names.filter((name) => name.toLowerCase().startsWith(begins));
      return {
        folders: found.map((name) => ({ name, path: `${folder}${name}/` })),
        up: folder === "C:/work/" ? null : "C:/work/",
        missing: begins !== "" && !names.some((name) => name.toLowerCase() === begins),
      };
    },
    addFolder: (_server, path) => projectOf(path),
    cloneRepository: (_server, repository) => projectOf(repository),
    create: async (_server, name) => ({ projectId: await projectOf(name), path: `C:/work/${name}` }),
  };
}

/** What is chosen in the dialog of the system. */
export const fixtureFolder = async () => "C:/work/orchard";

const ignored = [".env", ".env.local", "apps/web/.dev.vars", "coverage.json", "fixtures/tides-2026.sqlite", "logs/worker.log"];

export const fixtureElsewhere = (): typeof Elsewhere => ({
  start: (server, project) => ({
    name: findProject(server, project)?.title ?? project,
    server: "This computer",
    folder: "C:/work/harbor-api",
    address: "https://github.com/acme/harbor-api.git",
    ways: [
      { label: "SSH", address: "git@github.com:acme/harbor-api.git" },
      { label: "HTTPS", address: "https://github.com/acme/harbor-api.git" },
    ],
    into: "~/code/harbor-api",
  }),
  files: async (_server, _project, query) => ({
    files: ignored
      .filter((path) => path.includes(query))
      .map((path) => ({ path, size: path.endsWith(".sqlite") ? "Over 1 MB" : "1.25 KB", tooLarge: path.endsWith(".sqlite"), wanted: /\.env|\.dev\.vars/.test(path) })),
    more: true,
  }),
  cloneTo: async (_server, project, _to, choice) => {
    if (choice.folder.trim() === "") throw new Error("Choose a folder on the other computer.");
    return project;
  },
  bringFiles: async () => [],
});

export const fixturePullRequests = (): PullRequestSource => ({
  reference: (typed) => /^#?(\d+)$/.exec(typed.trim())?.[1] ?? null,
  find: async (_server, _project, reference) => {
    if (reference === "404") throw new Error("There is no pull request #404 in acme/harbor.");
    return { number: Number(reference), title: "Show the tide tables offline", from: "tide-tables", into: "main", state: "open" };
  },
  checkOut: async (_server, _project, _reference, worktree) => ({ branch: "tide-tables", worktreePath: worktree ? "C:/work/worktrees/tide-tables" : null, upToDate: true }),
});
