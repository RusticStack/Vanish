import { expect, test } from "nsh/test";
import { page, type Scenario } from "./scenario";

/** The projects page with harbor-api chosen. */
async function project(scenario: Scenario = {}) {
  const app = await page("projects", scenario);
  await app.press("role:button[Settings of harbor-api]");
  await app.waitFor("role:button[Choose an icon]");
  return app;
}

test("a project is renamed, and a name that is taken back or empty changes nothing", async () => {
  const app = await project();
  await app.clear("label:Name");
  await app.type("label:Name", "Harbor");
  app.keyboard.press("escape");
  await app.waitUntil(() => app.value("label:Name") === "harbor-api");
  await app.clear("label:Name");
  await app.submit("label:Name");
  await app.waitUntil(() => app.value("label:Name") === "harbor-api");
  await app.clear("label:Name");
  await app.type("label:Name", "Harbor");
  await app.submit("label:Name");
  await app.press("role:button[Choose an icon]");
  await app.waitFor("What Harbor shows in the sidebar and in lists.");
});

test("a name the server refuses stays in the field", async () => {
  const app = await project({ settings: { projects: { fails: "The server is busy." } } });
  await app.clear("label:Name");
  await app.type("label:Name", "Harbor");
  await app.submit("label:Name");
  await app.waitFor("Could not rename the project");
  expect(app.value("label:Name")).toBe("Harbor");
});

test("a project gets letters, an emoji or a picture, and goes back to its own", async () => {
  const app = await project();
  await app.press("role:button[Choose an icon]");
  await app.type("label:Search symbols", "rocket");
  await app.press("role:button[rocket]");
  await app.press("role:tab[Letters]");
  await app.clear("label:Letters");
  await app.type("label:Letters", "HAR");
  await app.waitFor("Enter one or two letters.");
  expect(app.enabled("role:button[Save]")).toBe(false);
  await app.press("role:tab[Picture]");
  await app.type("label:Search pictures", "logo");
  await app.press("role:button[assets/logo.png]");
  await app.press("role:button[Save]");
  await app.waitFor("The picture assets/logo.png.");
  await app.press("role:button[Choose an icon]");
  await app.press("role:button[Automatic]");
  await app.waitFor("The letters of its name.");
});

test("an action says what is missing, is saved, and only one runs for a new worktree", async () => {
  const app = await project();
  await app.press("role:button[Add an action]");
  await app.press("role:button[Save action]");
  await app.waitFor("Enter a name.");
  await app.type("role:dialog[Add action] >> label:Name", "Migrate");
  await app.type("role:dialog[Add action] >> label:Command", "bun run migrate");
  await app.press("role:switch[Run by itself when a worktree is created]");
  await app.press("role:button[Save action]");
  await app.waitFor("role:group[Migrate] >> Setup");
  expect(app.shows("role:group[Install] >> Setup")).toBe(false);
});

test("an action of the project's file is taken over, and the default list comes back", async () => {
  const app = await project();
  await app.press("role:button[Take from the project's file]");
  await app.press("role:menuitem[Lint]");
  await app.waitFor("role:button[Edit Lint]");
  await app.press("role:button[Use the default actions again]");
  await app.waitUntil(() => !app.shows("role:button[Edit Lint]"));
  await app.waitFor("This is the default list. A change here gives the project its own.");
});

test("an action is deleted after a question", async () => {
  const app = await project();
  await app.press("role:button[Edit Test]");
  await app.press("role:button[Delete]");
  await app.press("role:alertdialog[Delete the action Test?] >> role:button[Delete action]");
  await app.waitUntil(() => !app.shows("role:button[Edit Test]"));
});

test("folders are found by typing, added and taken out", async () => {
  const app = await project();
  await app.press("role:button[Take harbor-docs out of the project]");
  await app.waitUntil(() => !app.shows("role:group[/harbor-docs$/]"));
  await app.press("role:button[Add a folder]");
  await app.waitFor("role:button[paper-lantern]");
  await app.type("label:Folder", "pap");
  await app.waitUntil(() => !app.shows("role:button[harbor-web]"));
  await app.press("role:button[paper-lantern]");
  await app.press("role:button[Add folder]");
  await app.waitFor("role:group[/paper-lantern$/]");
});

test("commands of the project's file run only after approval", async () => {
  const app = await project({ settings: { projects: { layout: [{ kind: "create", title: "Create command", about: "Runs instead of Git to make a worktree.", command: "jj workspace add {path}", approved: false }] } } });
  await app.press("role:button[Approve: Create command]");
  await app.waitFor("role:button[Take back the approval: Create command]");
});

test("removing a project names what goes and shows all projects again", async () => {
  const app = await project();
  await app.press("role:button[Remove the project]");
  await app.waitFor("The project and its 4 threads go from Vanish. The files on the disk are not touched. This cannot be undone.");
  await app.press("role:alertdialog[Remove harbor-api?] >> role:button[Remove project]");
  await app.waitFor("Your projects");
});

test("a project on two servers has one name, can be kept apart, and goes from one or from both", async () => {
  const app = await project({ settings: { servers: ["local", "Workshop"].map((server) => ({ server, settings: {}, away: false })), projects: { twin: true } } });
  await app.waitFor("Remove this project everywhere");
  await app.clear("label:Name");
  await app.type("label:Name", "Harbor");
  await app.submit("label:Name");
  await app.press("role:combobox[/^Grouping rule for .+ on This computer$/]");
  await app.press("role:option[Keep separate]");
  await app.waitFor("role:button[Remove the project]");
  await app.press("role:combobox[/^Grouping rule for .+ on This computer$/]");
  await app.press("role:option[Default (Group by repository)]");
  await app.press("role:button[Remove the project everywhere]");
  await app.waitFor("Its 2 checkouts and 7 threads go from Vanish, on every server. The files on the disk are not touched. This cannot be undone.");
  await app.press("role:alertdialog[Remove Harbor everywhere?] >> role:button[Cancel]");
  await app.press("role:button[/^Remove the checkout .+ on Workshop$/]");
  await app.press("role:alertdialog[Remove Harbor from Workshop?] >> role:button[Remove checkout]");
  await app.waitFor("role:button[Remove the project]");
});

test("the default actions of a server are changed while all projects are chosen", async () => {
  const app = await page("projects");
  await app.press("role:button[Edit Install]");
  await app.clear("role:dialog[Edit action] >> label:Command");
  await app.type("role:dialog[Edit action] >> label:Command", "pnpm install");
  await app.press("role:button[Save changes]");
  await app.waitFor("pnpm install");
});
