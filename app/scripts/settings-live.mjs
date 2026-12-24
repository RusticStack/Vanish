// Runs SettingsLive.test.tsx against the real server: node scripts/settings-live.mjs <vanish program> <empty folder>
// Then it asks the server what it kept. ONLY names the test to run.
import assert from "node:assert/strict";
import { serve, test, world } from "./live-world.mjs";

const [program, folder] = process.argv.slice(2);
if (!program || !folder) throw new Error("settings-live.mjs <vanish program> <empty folder>");
const place = world(folder);

const ofFile = { scripts: [{ name: "Lint", command: "echo lint", icon: "lint" }] };
const logo = '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8"><path fill="#3a6df0" d="M0 0h8v8H0z"/></svg>';
const harbor = place.repository("harbor", { "vanish.json": JSON.stringify(ofFile), "logo.svg": logo, "a.txt": "a\n" });
place.git(harbor, "branch", "develop");
const lantern = place.repository("lantern", { "a.txt": "a\n" });

// The same repository twice. Its address leads nowhere.
const atlas = ["atlas", "atlas-copy"].map((name) => {
  const dir = place.repository(name, { "a.txt": "a\n" });
  place.git(dir, "remote", "add", "origin", "https://git.example.invalid/acme/atlas.git");
  return dir;
});

const only = process.env.ONLY;
let code = 1;
const server = await serve(place, program);
try {
  await server.project("harbor", harbor);
  await server.project("lantern", lantern);
  await server.project("atlas", atlas[0]);
  await server.project("atlas-copy", atlas[1]);
  await server.chat("open", "harbor", "Work in harbor", { branch: "main" });
  for (const [id, title] of [["old", "Split the upload worker"], ["older", "Draft the landing page"]]) {
    await server.chat(id, "harbor", title, { branch: "main" });
    await server.call("orchestration.dispatchCommand", { type: "thread.archive", commandId: `archive:${id}`, threadId: id });
  }
  code = await test("SettingsLive.test.tsx", server, only ? ["--filter", only] : []);

  const { settings } = await server.call("server.getConfig", {});
  const archived = await server.call("orchestration.getArchivedShellSnapshot", {});
  const kept = {
    keepAwake: settings.keepAwakeWhileAgentsWork,
    ofHarbor: settings.projectSettingsOverrides.harbor?.sidebarAutoSettleOnMerge,
    everywhere: settings.sidebarAutoSettleOnMerge,
    archived: archived.threads.map((thread) => thread.title),
    projects: archived.projects.map((project) => project.title).sort(),
  };
  console.log(JSON.stringify(kept, null, 1));
  if (code === 0 && !only) assert.deepEqual(kept, { keepAwake: false, ofHarbor: !kept.everywhere, everywhere: kept.everywhere, archived: ["Draft the landing page"], projects: ["Atlas", "harbor", "Paper lantern"].sort() });
} finally {
  await server.stop();
}
process.exit(code);
