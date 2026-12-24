// Two computers of one person on real connections: `node scripts/machines-live.mjs <vanish program>
// <empty folder>` starts their servers with stand-ins for the agents and runs this file. A plain
// `nsh test` skips it.
import { expect, open, test, type App } from "nsh/test";
import { Live } from "vanish-native";

const LONG = { timeout: 60_000 };
const live = (name: string, body: () => Promise<void>) => (Live.fixtures() ? test.skip : test)(name, body, 240_000);

async function chat(title: string) {
  const storage = { "vanish.settings": JSON.stringify({ introSeen: true }) };
  // The last test asks an opened port itself.
  const app = await open("./App.tsx", { platform: "windows", width: 1280, height: 860, storage, network: "live" });
  await app.waitFor(`role:button[${title}]`, LONG);
  await app.press(`role:button[${title}]`);
  await app.waitFor(`role:header[${title}]`, LONG);
  return app;
}
const pressMenu = async (app: App, item: string) => {
  await app.waitFor(`role:menuitem[${item}]`, LONG);
  await app.press(`role:menuitem[${item}]`);
};

/** Opens a chat, types something and asks for another computer. */
async function leave(title: string) {
  const app = await chat(title);
  await app.waitFor("text:/codex heard Remember the number 42/", LONG);
  await app.type("label:Message", "Go on there");
  await app.rightClick(`role:button[${title}]`);
  await pressMenu(app, "Continue on another machine…");
  return app;
}
async function goOnThere(app: App) {
  await app.waitFor("role:dialog", { state: "gone", ...LONG });
  // The script looks up on which of the two computers this message arrives.
  await app.waitUntil(() => app.value("label:Message") === "Go on there" && app.enabled("label:Message"), LONG);
  await app.waitFor("text:/codex heard Remember the number 42/", LONG);
  await app.press("label:Message");
  await app.keyboard.press("enter");
  await app.waitFor("text:/codex heard [^]*Go on there/", LONG);
}

live("a chat goes on on the other computer, with what was typed and not sent", async () => {
  const app = await leave("Make the list faster");
  await app.waitFor("role:button[Move to Laptop]", LONG);
  await app.press("role:button[Move to Laptop]");
  await goOnThere(app);
});

live("a chat takes its project along to a computer that does not have it", async () => {
  const app = await leave("Plant another tree");
  await app.waitFor("role:button[Add project and move]", LONG);
  await app.press("role:button[Add project and move]");
  const clone = "text:/^Clone to /";
  await app.waitFor(clone, LONG);
  await app.waitUntil(() => app.enabled(clone), LONG);
  await app.press(clone);
  await goOnThere(app);
});

live("an agent on the other computer shows beside the chat that asked it, and opens", async () => {
  const app = await chat("Give work away");
  await app.waitFor("role:button[Count the orchards]", LONG);
  await app.waitFor("on Laptop", LONG);
  await app.press("role:button[Count the orchards]");
  await app.waitFor("text:/codex heard [^]*Hold on/", LONG);
});

live("a dev server of the other computer opens in the browser of this one, and closes", async () => {
  const app = await chat("Look at the page");
  const row = "role:button[/^Open localhost:/]";
  await app.waitFor(row, LONG);
  await app.rightClick(row);
  await pressMenu(app, "Open in browser");
  await app.waitUntil(() => app.openedUrls().length === 1, LONG);
  const [address] = app.openedUrls();
  expect(await (await fetch(address)).text()).toBe("from the laptop");
  await app.waitFor("text:/^Here at localhost:/");
  await app.rightClick(row);
  await pressMenu(app, "Close port on this computer");
  await app.waitFor("text:/^Here at localhost:/", { state: "gone" });
  expect(await fetch(address).then(() => "open", () => "closed")).toBe("closed");
});
