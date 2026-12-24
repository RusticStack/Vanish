import { expect, open, test, type OpenOptions } from "nsh/test";
import { add, close, EMPTY, follow, freeId, idleTerminal, split, step, terminalsOf } from "./layout";

const settled = { "vanish.settings": JSON.stringify({ introSeen: true }) };
const start = (options: OpenOptions = {}) => open("../../../App.tsx", { platform: "windows", width: 1280, height: 800, storage: settled, ...options });
type App = Awaited<ReturnType<typeof start>>;

const listing = (run: string, ...ids: string[]) => ({
  run,
  terminals: ids.map((id) => ({ id: id.replace(/[!*]/, ""), label: "", running: !id.endsWith("!"), busy: id.endsWith("*"), exitCode: id.endsWith("!") ? 0 : null })),
});
const drawer = { elsewhere: new Set<string>(), adopt: true };

test("closing hands over to the neighbor in the tab, then to the one at its place", () => {
  let layout = add(add(EMPTY, "a"), "b");
  layout = split(split(layout, "c", false), "d", true);
  expect(layout.groups.map((group) => group.terminals)).toEqual([["a"], ["b", "c", "d"]]);
  expect(layout.groups[1]!.stacked).toBe(true);
  expect(close(layout, "d").active).toBe("c");
  expect(close(close(close(layout, "d"), "c"), "b").active).toBe("a");
  expect(close(layout, "a").active).toBe("d");
  expect(step(layout, 1).active).toBe("a");
  expect(terminalsOf(split(split(layout, "e", true), "f", true))).toHaveLength(5);
});

test("terminals closed elsewhere go, and those of a restarted server stay", () => {
  const layout = add(add(EMPTY, "term-1"), "term-2");
  const before = follow(layout, listing("1", "term-1", "term-2"), drawer);
  expect(terminalsOf(follow(before, listing("1", "term-2"), drawer))).toEqual(["term-2"]);
  // Also when tabs came and went in between.
  expect(terminalsOf(follow(add(close(before, "term-1"), "term-3"), listing("1"), drawer))).toEqual(["term-3"]);
  expect(terminalsOf(follow(before, listing("2"), drawer))).toEqual(["term-1", "term-2"]);
  expect(terminalsOf(follow(before, listing("1", "term-1!", "term-2", "term-3"), drawer))).toEqual(["term-2", "term-3"]);
  expect(terminalsOf(follow(before, listing("1", "term-1", "term-2", "term-3"), { elsewhere: new Set(["term-3"]), adopt: true }))).toEqual(["term-1", "term-2"]);
});

test("a script takes a shell with nothing in it", () => {
  const layout = add(add(add(EMPTY, "term-1"), "term-2"), "term-3");
  const none = new Set<string>();
  expect(idleTerminal(layout, listing("1", "term-1", "term-2", "term-3"), none)).toBe("term-3");
  expect(idleTerminal(layout, listing("1", "term-1", "term-2", "term-3*"), none)).toBe("term-1");
  expect(idleTerminal(layout, listing("1", "term-1*", "term-2", "term-3*"), new Set(["term-2"]))).toBe(null);
  expect(freeId(["term-1", "term-3"], false)).toBe("term-2");
});

const gone = (app: App, what: string) => app.waitUntil(() => !app.shows(what));
const queue = async (options?: OpenOptions) => {
  const app = await start(options);
  await app.press("role:button[Refactor the event queue]");
  await app.keyboard.press("ctrl+j");
  await app.waitFor("label:Terminal 1");
  return app;
};
const type = async (app: App, line: string, terminal = "Terminal 1") => {
  await app.type(`label:${terminal}`, line);
  await app.keyboard.press("enter");
};

test("the drawer opens with a shell that has the keyboard, and keeps it while it is hidden", async () => {
  const app = await queue();
  await type(app, "echo hello");
  await app.waitFor("hello");
  await app.keyboard.press("ctrl+j");
  await gone(app, "hello");
  // The composer has the keyboard again.
  await app.keyboard.press("o");
  await app.waitUntil(() => app.value("id:message") === "o");
  await app.keyboard.press("ctrl+j");
  await app.waitFor("hello");
});

test("a chat that comes with its terminals leaves the keyboard to the message", async () => {
  const app = await queue();
  await app.press("role:button[Fix the flaky upload test]");
  await gone(app, "role:region[Terminal drawer]");
  await app.press("role:button[Refactor the event queue]");
  await app.waitFor("label:Terminal 1");
  await app.keyboard.press("o");
  await app.waitUntil(() => app.value("id:message") === "o");
});

test("tabs and splits by key, and closing asks first", async () => {
  const app = await queue();
  await app.keyboard.press("ctrl+d");
  await app.waitFor("Side by side");
  await app.keyboard.press("ctrl+n");
  await app.waitFor("role:tab[Terminal 3]");
  await app.press("role:tab[Terminal 2]");
  await type(app, "echo second", "Terminal 2");
  await app.waitFor("second");
  await app.keyboard.press("ctrl+w");
  await app.waitFor('Close terminal "Terminal 2"?');
  await app.press("role:button[Close]");
  await gone(app, "role:tab[Terminal 2]");
  await app.waitFor("role:tab[Terminal 1]");
});

test("a shell that fails stays with its code and starts again; one that ends well goes", async () => {
  const app = await queue();
  await type(app, "exit 3");
  await app.waitFor("The shell ended with code 3.");
  await app.press("role:button[Restart]");
  await gone(app, "The shell ended with code 3.");
  await type(app, "exit");
  await gone(app, "role:region[Terminal drawer]");
});

test("the search counts from the newest", async () => {
  const app = await queue();
  await type(app, "echo one");
  await type(app, "echo one");
  await app.keyboard.press("ctrl+shift+f");
  await app.type("label:Find in terminal", "one");
  await app.waitFor("1/4");
  await app.keyboard.press("enter");
  await app.waitFor("2/4");
  await app.keyboard.press("shift+enter");
  await app.waitFor("1/4");
  await app.keyboard.press("escape");
  await gone(app, "1/4");
  await type(app, "echo back");
  await app.waitFor("back");
});

test("a project script runs in the drawer", async () => {
  const app = await start();
  await app.press("role:button[Refactor the event queue]");
  await app.press("role:button[Run Dev server]");
  await app.waitUntil(() => app.texts().some((text) => text.includes("pnpm dev")));
  // In the terminal that key is the shell's own.
  await app.keyboard.press("ctrl+j");
  await gone(app, "role:region[Terminal drawer]");
  await app.keyboard.press("ctrl+k");
  await app.waitFor("role:dialog[Command palette]");
  await app.type("label:Commands", "run dev server");
  await app.keyboard.press("enter");
  // It ends with the chat, so each run has a shell of its own.
  await app.waitFor("role:tab[Terminal 2]");
});
