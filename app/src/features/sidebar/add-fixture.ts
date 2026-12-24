// Invented folders for the add project dialog, for tests and pictures.
import { client } from "../../shell/api";
import type { Adding } from "./add-data";

const tree: Record<string, string[]> = {
  "C:/work/": ["harbor-api", "lighthouse", "orchard", "paper-lantern", "tide-tables"],
  "C:/work/lighthouse/": ["docs", "src"],
};

export function fixtureAdding(): Adding {
  const nameOf = (path: string) => path.replace(/\/+$/, "").split("/").pop() ?? path;
  const made = async (server: string, title: string) => {
    const project = await client().cloneRepository(server, title);
    return { server, projectId: project.id };
  };
  return {
    home: () => "C:/work/",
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
    addFolder: (server, path) => made(server, nameOf(path)),
    clone: (server, repository) => made(server, repository),
    create: (server, name) => made(server, name),
  };
}
