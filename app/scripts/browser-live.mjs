// Runs BrowserLive.test.tsx against the real server and its real browser, on invented pages:
// node scripts/browser-live.mjs <vanish program> <chrome-headless-shell program> <empty folder> [options of nsh test]
// NSH names the nsh program. Pictures need the options --target windows --headless.
import { cpSync, mkdirSync } from "node:fs";
import { createServer } from "node:http";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { serve, test, world } from "./live-world.mjs";

const [program, shell, folder, ...options] = process.argv.slice(2);
if (!program || !shell || !folder) throw new Error("browser-live.mjs <vanish program> <chrome-headless-shell program> <empty folder>");
const here = world(folder);
// The server finds the browser where it would have installed it: tools/chrome-headless-shell/{platform}/{version}.
const installed = dirname(shell);
cpSync(installed, join(here.at("data"), "tools", ...installed.replaceAll("\\", "/").split("/").slice(-3)), { recursive: true });

const page = (title, body) => `<!doctype html><meta name="viewport" content="width=device-width"><title>${title}</title>
<style>body{font:16px system-ui;margin:24px;color:#1c1f24;background:#fff}button,input{font:inherit;padding:8px 12px}article{padding:16px 0;border-top:1px solid #ddd}@media(prefers-color-scheme:dark){body{background:#111;color:#eee}}</style>${body}`;
const orders = Array.from({ length: 200 }, (_, i) => `<article><h2>Order ${i + 1}</h2><p>Three containers wait at the quay for their papers.</p></article>`).join("");
const pages = {
  "/": page("Harbor", '<h1>Harbor</h1><p><a href="/orders">All orders</a></p><form action="/found"><input name="q" aria-label="Search" placeholder="Search"> <button>Find</button></form><p><button onclick="document.title = prompt(\'Name the ship\') ?? \'Nothing\'">Name</button></p>'),
  "/orders": page("Orders", `<h1>Orders</h1>${orders}`),
  "/quay": page("Quay", '<a href="/orders" style="display:block;height:90vh">To the orders</a>'),
  "/later": page("Later", "<h1>Later</h1>"),
  "/beside": page("Beside", "<h1>Beside</h1>"),
  "/talks": page("Talks", "<h1>Talks</h1><script>console.log('Ships', 3); console.warn('Berth 2 has no crane'); onclick = () => { throw new Error('Sunk'); };</script>"),
  // The page scrolls by itself, a step with every frame it draws.
  "/moving": page("Moving", `<h1>Moving</h1>${orders}<script>let y = 0;const step = () => { y = (y + 8) % 12000; scrollTo(0, y); requestAnimationFrame(step); };step();</script>`),
};
const show = (chat) => server.call("preview.open", { threadId: chat, url: "http://localhost:47632/orders", runtime: "server", reveal: true });
const site = createServer((request, response) => {
  const url = new URL(request.url, "http://localhost");
  // Somebody else opens a page in a chat, two seconds after one of these was asked for.
  const chat = { "/later": "thread-harbor", "/beside": "thread-nets" }[url.pathname];
  if (chat) setTimeout(() => show(chat).catch(console.error), 2000);
  const body = url.pathname === "/found" ? page(`Found ${url.searchParams.get("q")}`, "<h1>Found</h1>") : pages[url.pathname];
  response.writeHead(body ? 200 : 404, { "content-type": "text/html; charset=utf-8" }).end(body ?? page("Nothing", "Nothing here"));
});
await new Promise((go, fail) => site.once("error", fail).listen(47632, "127.0.0.1", go));

// The pictures of the test go there; NSH makes no folder for them.
mkdirSync(fileURLToPath(new URL("../.nsh/test", import.meta.url)), { recursive: true });
const server = await serve(here, program);
let result = 1;
try {
  await server.project("harbor", here.repository("harbor", { "README.md": "# Harbor\n", "berths.html": page("Berths", "<h1>Berths</h1><p>Four are free.</p>") }));
  await server.chat("thread-harbor", "harbor", "Look at the harbor", { branch: "main" });
  await server.chat("thread-crews", "harbor", "Look at the crews", { branch: "main" });
  await server.chat("thread-nets", "harbor", "Mend the nets", { branch: "main" });
  await server.chat("thread-crates", "harbor", "Count the crates", { branch: "main" });
  // This page is there before the app is.
  await show("thread-crates");
  console.log(`server ${server.url}, process ${server.pid}`);
  // A program without a window has no folder for its own files unless it is told one.
  result = await test("BrowserLive.test.tsx", { ...server, env: { ...server.env, VANISH_HOME: here.at("app") } }, options);
} finally {
  await server.stop();
  site.close();
}
process.exit(result);
