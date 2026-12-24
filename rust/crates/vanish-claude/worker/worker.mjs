// Hosts the unmodified Claude Agent SDK for vanish-claude, one process for all sessions.
// JSON lines on stdin/stdout. It only passes options, messages, permission answers and MCP
// traffic through; every decision is made by the Rust side, which also sets the limits.
import * as sdk from "@anthropic-ai/claude-agent-sdk";
import { subscribe } from "node:diagnostics_channel";
import { once } from "node:events";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { readdir, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";

const sessions = new Map();
let asked = 0;
let maxLine = Infinity;
process.stdout.setMaxListeners(0);

// One session's failure must not end the chats of the others.
const report = (error) => process.stderr.write(`claude worker: ${error?.stack ?? error}\n`);
process.stderr.on("error", () => {});
process.on("uncaughtException", report);
process.on("unhandledRejection", report);
// Rust is gone.
process.stdout.on("error", shutdown);

const describe = (error) => String(error?.message ?? error);

function encode(frame) {
  const line = `${JSON.stringify(frame)}\n`;
  if (Buffer.byteLength(line) > maxLine) throw new Error(`the CLI's ${frame.ev} is too large`);
  return line;
}

// Waiting for drain stops the SDK from being read faster than Rust reads us. Never rejects.
function write(line) {
  if (!process.stdout.write(line)) return once(process.stdout, "drain").catch(() => {});
}

const send = (frame) => write(encode(frame));

// The SDK does not tell which programs it starts. Rust ends what they leave behind.
subscribe("child_process", ({ process: program }) => {
  program.once("spawn", () => send({ ev: "started", pid: program.pid }));
  program.once("exit", () => send({ ev: "exited", pid: program.pid }));
});

// Messages and stderr go out only while Rust has credit (in bytes) for the session. The rest
// waits here, because the SDK reads and queues what the CLI writes whether or not anyone iterates.
function forward(session, frame) {
  if (session.over) return;
  const line = encode(frame);
  if (session.credit > 0 && session.backlog.length === 0) {
    session.credit -= Buffer.byteLength(line);
    return write(line);
  }
  session.backlog.push(line);
  session.held += Buffer.byteLength(line);
  if (session.held > session.maxHeld && session.backlog.length > 1) {
    send({ ev: "end", session: session.id, error: "Claude's output was not read in time" });
    drop(session);
  }
}

function grant(session, bytes) {
  session.credit += bytes;
  let sent = 0;
  while (session.credit > 0 && sent < session.backlog.length) {
    const line = session.backlog[sent++];
    session.held -= Buffer.byteLength(line);
    session.credit -= Buffer.byteLength(line);
    write(line);
  }
  session.backlog.splice(0, sent);
  if (session.backlog.length === 0 && session.last) release(session);
}

// The end of a session follows whatever is still held back for it.
function release(session) {
  send(session.last);
  drop(session);
}

function drop(session) {
  session.over = true;
  session.backlog = [];
  sessions.delete(session.id);
  session.input.end();
  session.query?.close();
  if (session.folder) {
    try {
      rmSync(session.folder, { recursive: true, force: true, maxRetries: 3 });
    } catch (error) {
      report(error);
    }
  }
}

// The SDK puts a settings object on claude's command line, which other programs can read, and the
// user's own settings can hold keys. A file of this user's alone keeps them out.
function settingsFile(session, settings) {
  session.folder = mkdtempSync(join(tmpdir(), `vanish-claude-${process.pid}-`));
  const file = join(session.folder, "settings.json");
  writeFileSync(file, JSON.stringify(settings), { mode: 0o600 });
  return file;
}

// A worker that was killed could not remove its files, which can hold keys.
async function removeLeft() {
  for (const name of await readdir(tmpdir())) {
    const pid = Number(/^vanish-claude-(\d+)-/.exec(name)?.[1]);
    if (!pid) continue;
    try {
      process.kill(pid, 0);
    } catch (error) {
      if (error.code === "ESRCH") await rm(join(tmpdir(), name), { recursive: true, force: true });
    }
  }
}

function inbox() {
  const items = [];
  let wake;
  let ended = false;
  return {
    push(item) {
      items.push(item);
      wake?.();
    },
    end() {
      ended = true;
      wake?.();
    },
    async *[Symbol.asyncIterator]() {
      for (;;) {
        while (items.length > 0) yield items.shift();
        if (ended) return;
        await new Promise((resolve) => (wake = resolve));
      }
    },
  };
}

function ask(session, kind, payload, signal) {
  const id = ++asked;
  return new Promise((resolve) => {
    const line = encode({ ev: "ask", session: session.id, id, kind, payload });
    session.asks.set(id, resolve);
    signal?.addEventListener("abort", () => send({ ev: "cancel", session: session.id, id }), {
      once: true,
    });
    write(line);
  });
}

// An in-process MCP server whose JSON-RPC traffic is carried to Rust untouched.
function mcpBridge(session, name) {
  return {
    async connect(transport) {
      session.mcp.set(name, transport);
      transport.onmessage = (message) =>
        send({ ev: "mcp", session: session.id, server: name, message });
      await transport.start?.();
    },
    async close() {},
  };
}

function open({ session: id, options, hooks, elicitation, userDialog, sdkMcpServers, ...limits }) {
  maxLine = limits.lineBytes;
  const session = {
    id,
    input: inbox(),
    asks: new Map(),
    mcp: new Map(),
    credit: limits.credit,
    maxHeld: limits.backlogBytes,
    backlog: [],
    held: 0,
  };
  const full = {
    ...options,
    canUseTool: (toolName, input, { signal, ...context }) =>
      ask(session, "canUseTool", { toolName, input, options: context }, signal),
    stderr: (data) => forward(session, { ev: "stderr", session: id, data }),
  };
  if (elicitation) {
    full.onElicitation = (request, { signal }) => ask(session, "elicitation", request, signal);
  }
  if (userDialog) {
    full.onUserDialog = (request, { signal }) => ask(session, "userDialog", request, signal);
  }
  for (const event of hooks ?? []) {
    full.hooks ??= {};
    full.hooks[event] = [
      {
        hooks: [
          (input, toolUseID, { signal }) =>
            ask(session, "hook", { event, input, toolUseID }, signal),
        ],
      },
    ];
  }
  for (const name of sdkMcpServers ?? []) {
    full.mcpServers = {
      ...full.mcpServers,
      [name]: { type: "sdk", name, instance: mcpBridge(session, name) },
    };
  }
  sessions.set(id, session);
  void run(session, full);
}

async function run(session, options) {
  let error;
  try {
    if (typeof options.settings === "object") {
      options.settings = settingsFile(session, options.settings);
    }
    session.query = sdk.query({ prompt: session.input, options });
    for await (const message of session.query) {
      await forward(session, { ev: "message", session: session.id, message });
    }
  } catch (caught) {
    error = describe(caught);
  }
  if (session.over) return;
  session.last = { ev: "end", session: session.id, error };
  if (session.backlog.length === 0) release(session);
}

async function call({ id, session, method, args }) {
  try {
    const target = session === undefined ? sdk : sessions.get(session)?.query;
    if (typeof target?.[method] !== "function") throw new Error(`no such method: ${method}`);
    await send({ ev: "result", id, value: (await target[method](...(args ?? []))) ?? null });
  } catch (error) {
    await send({ ev: "result", id, error: describe(error) });
  }
}

const handlers = {
  open,
  call,
  prompt: ({ session, message }) => sessions.get(session)?.input.push(message),
  credit: ({ session, bytes }) => {
    const found = sessions.get(session);
    if (found) grant(found, bytes);
  },
  end: ({ session }) => sessions.get(session)?.input.end(),
  close: ({ session }) => {
    const found = sessions.get(session);
    if (found) drop(found);
  },
  answer: ({ session, id, value }) => {
    const asks = sessions.get(session)?.asks;
    asks?.get(id)?.(value);
    asks?.delete(id);
  },
  // Rejects when the CLI closed the server meanwhile.
  mcp: ({ session, server, message }) => sessions.get(session)?.mcp.get(server)?.send(message),
};

function shutdown() {
  for (const session of [...sessions.values()]) {
    try {
      drop(session);
    } catch (error) {
      report(error);
    }
  }
  // Give the SDK a moment to end its claude processes before the worker goes.
  setTimeout(() => process.exit(0), 2000).unref();
}

removeLeft().catch(report);

for await (const line of createInterface({ input: process.stdin, crlfDelay: Infinity })) {
  if (line.length === 0) continue;
  try {
    const frame = JSON.parse(line);
    handlers[frame.op]?.(frame)?.catch?.(report);
  } catch (error) {
    report(error);
  }
}
shutdown();
