// Uses the server as any MCP client does, with the official SDK, and prints what it got.
// node sdk.mjs <folder of @modelcontextprotocol/sdk> <url> <token>
import { pathToFileURL } from "node:url";

const [, , folder, url, token] = process.argv;
const load = (file) => import(pathToFileURL(`${folder}/dist/esm/client/${file}`).href);
const { Client } = await load("index.js");
const { StreamableHTTPClientTransport } = await load("streamableHttp.js");

const connect = async (extra = {}) => {
  const client = new Client({ name: "test", version: "1.0.0" });
  const headers = { authorization: `Bearer ${token}`, "x-vanish-app": "agent", ...extra };
  await client.connect(new StreamableHTTPClientTransport(new URL(url), { requestInit: { headers } }));
  return client;
};

const all = await connect();
const names = async (client) => (await client.listTools()).tools.map((tool) => tool.name);
const started = Date.now();
let progress = 0;
const wait = await all.callTool(
  { name: "vanish_thread_wait", arguments: { threadId: "thread:limited", timeoutMs: 7000 } },
  undefined,
  { onprogress: () => progress++, timeout: 60_000 },
);
const waited = Date.now() - started;
const stopper = new AbortController();
setTimeout(() => stopper.abort(), 300);
const stopped = await all
  .callTool(
    { name: "vanish_thread_wait", arguments: { threadId: "thread:limited", timeoutMs: 40000 } },
    undefined,
    { signal: stopper.signal, timeout: 60_000 },
  )
  .then((answer) => JSON.stringify(answer), () => "stopped");
const proxy = await connect({ "x-vanish-tool-exposure": "deferred-proxy" });
const direct = await connect({ "x-vanish-direct-tools": "1" });
const result = {
  server: all.getServerVersion().name,
  tools: (await names(all)).length,
  proxy: await names(proxy),
  direct: await names(direct),
  list: (await all.callTool({ name: "vanish_thread_list", arguments: {} })).structuredContent.total,
  search: (await proxy.callTool({ name: "tool_search", arguments: { query: "remind me" } })).content[0].text,
  unknown: (await all.callTool({ name: "vanish_thread_read", arguments: { threadId: "nope" } })).isError,
  wait: wait.structuredContent,
  waited,
  progress,
  stopped,
};
console.log(JSON.stringify(result));
await Promise.all([all.close(), proxy.close(), direct.close()]);
