// Writes parity.json by running the TypeScript original. Run from anywhere with Node 24 or newer:
//   node rust/crates/vanish-ssh/tests/fixtures/generate.mjs
import * as fs from "node:fs";
import { createRequire } from "node:module";
import * as os from "node:os";
import * as path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const repo = path.resolve(here, "../../../../..");
const require = createRequire(path.join(repo, "packages/ssh/package.json"));
const load = (file) => import(pathToFileURL(file).href);
const dependency = (name) => load(require.resolve(name));

const Effect = await dependency("effect/Effect");
const NodeServices = await dependency("@effect/platform-node/NodeServices");
const config = await load(path.join(repo, "packages/ssh/src/config.ts"));
const command = await load(path.join(repo, "packages/ssh/src/command.ts"));
const auth = await load(path.join(repo, "packages/ssh/src/auth.ts"));

// Functions that are not exported, or live in modules that need the app to load, are cut out of
// their source file and run on their own.
const scratch = fs.mkdtempSync(path.join(os.tmpdir(), "vanish-ssh-fixtures-"));
async function extract(file, names) {
  const source = fs.readFileSync(path.join(repo, file), "utf8").replaceAll("\r\n", "\n");
  const parts = names.map((name) => {
    const start = source.search(new RegExp(`^(export )?function ${name}\\(`, "m"));
    if (start < 0) throw new Error(`${name} is not in ${file}`);
    return source.slice(start, source.indexOf("\n}\n", start) + 3).replace(/^export /, "");
  });
  const out = path.join(scratch, `${names[0]}.ts`);
  fs.writeFileSync(
    out,
    `const msg = (strings) => Array.isArray(strings) ? strings.join("") : strings;\n` +
      `const mSource = (value) => value;\nconst SAFE_SHELL_ARG = /^[\\w@%+=:,./-]+$/u;\n` +
      `const shellSingleQuote = (value) => \`'\${value.replaceAll("'", "'\\\\''")}'\`;\n` +
      `${parts.join("\n")}\nexport { ${names.join(", ")} };\n`,
  );
  return load(out);
}
const manual = await extract("apps/web/src/components/settings/ConnectionsSettings.logic.ts", [
  "parseManualDesktopSshTarget",
  "decodeSshUriUsername",
]);
const row = await extract("apps/web/src/components/settings/EnvironmentRow.tsx", [
  "formatDesktopSshTarget",
]);
const hostKey = await extract("packages/ssh/src/command.ts", [
  "hostKeyVerificationMessage",
  "terminalArg",
]);

const known = (hosts) => hosts.map((host) => `${host} ssh-ed25519 AAAA`).join("\n");
const scenarios = {
  includes: {
    config: [
      "Host devbox devbox-admin",
      "  HostName 'devbox.example.com'",
      "Host=equalsbox",
      "Host *",
      "Include=config.d/*.conf",
      "Include teams/*/*.conf",
    ].join("\n"),
    "config.d/team.conf": "Host staging\n  HostName staging.example.com\nHost *\n  ServerAliveInterval 30",
    "teams/one/hosts.conf": "Host fixture\n  HostName fixture.example.com\n",
    known_hosts: known([
      "devbox.example.com",
      "staging.example.com",
      "known.example.com",
      "|1|hashed|entry",
      "[bastion.example.com]:2222",
    ]),
  },
  "quoting and comments": {
    config: [
      "# Host commented",
      'Host "quoted name" plain # trailing comment',
      "  HostName quoted.example.com",
      "Host broken\"quote",
      "  HostName broken.example.com",
      "Host hash#inside escaped\\ space",
      "Host \tindented\r",
      "\t HOSTNAME = %h.internal",
      "Host !negated * ?wild tail",
      "  HostName %p.example.com",
    ].join("\r\n"),
  },
  "ports and known hosts": {
    config: [
      "Host web",
      "  HostName web.example.com",
      "  Port 2222",
      "Host db",
      "  HostName db.example.com",
      "Host odd",
      "  HostName odd.example.com",
      "  Port 99999",
      "Host env",
      "  HostName ${HOST}",
      "Host twice",
      "  HostName first.example.com",
      "Host twice",
      "  HostName second.example.com",
    ].join("\n"),
    known_hosts: [
      "# comment",
      known([
        "web",
        "web.example.com",
        "[web.example.com]:2222",
        "[web.example.com]:2200",
        "db.example.com",
        "[db.example.com]:22",
        "[db.example.com]:23",
        "[odd.example.com]:4000",
        "odd.example.com",
        "first.example.com",
        "second.example.com",
        "gitlab.com,gitlab-alias",
        "port.example.com:22",
        "::1",
        "2001:db8::1",
        "*.wild.example.com",
        "Upper.example.com",
        "upper.example.com",
        "under_score",
        "under-score",
        "under.score",
        "a10",
        "a9",
        "A1",
      ]),
      "@cert-authority *.ca.example.com ssh-ed25519 D",
      "@cert-authority ca.example.com ssh-ed25519 I",
      "@cert-authority @cert-authority double.example.com ssh-ed25519 J",
      "@revoked revoked.example.com ssh-ed25519 K",
    ].join("\n"),
  },
  "match blocks and conditional includes": {
    config: [
      "Match host anything",
      "  HostName matched.example.com",
      "Host after",
      "  HostName after.example.com",
      "Host scoped",
      "  Include scoped.conf",
      "Host other",
      "  Include scoped.conf",
      "Include broken/%h.conf",
      "Host late",
      "  HostName late.example.com",
      "Include missing.conf nothing/*.conf",
      "Include ~/.ssh/tilde.conf",
    ].join("\n"),
    "scoped.conf": "HostName scoped.example.com\nHost inner\n  HostName inner.example.com",
    "tilde.conf": "Host tilde\n  HostName tilde.example.com",
    known_hosts: known(["after.example.com", "[after.example.com]:2022", "late.example.com"]),
  },
  "no files": {},
  "globs and repeats": {
    config: "Include conf.?\nInclude conf.1\nInclude .hidden*\nInclude c*\nHost last",
    "conf.1": "Host one\n  HostName one.example.com",
    "conf.2": "Host two",
    "conf.10": "Host ten",
    ".hidden.conf": "Host hidden",
  },
};

const discovery = [];
for (const [name, files] of Object.entries(scenarios)) {
  const home = fs.mkdtempSync(path.join(scratch, "home-"));
  for (const [file, content] of Object.entries(files)) {
    const target = path.join(home, ".ssh", file);
    fs.mkdirSync(path.dirname(target), { recursive: true });
    fs.writeFileSync(target, content);
  }
  const hosts = await Effect.runPromise(
    config.discoverSshHosts({ homeDir: home }).pipe(Effect.provide(NodeServices.layer)),
  );
  discovery.push({ name, files, hosts });
}

const run = (fn) => {
  try {
    return { ok: fn() };
  } catch (error) {
    return { error: error.message };
  }
};
const manualInputs = [
  ["", "", ""],
  ["  devbox ", "", ""],
  ["julius@devbox", "", ""],
  ["julius@devbox", "root", ""],
  ["devbox:2222", "", ""],
  ["devbox:2222", "", "22"],
  ["devbox", "", "0"],
  ["devbox", "", "65536"],
  ["devbox", "", "12a"],
  ["devbox:0", "", ""],
  ["[::1]:2200", "", ""],
  ["[fe80::1]", "", ""],
  ["::1", "", ""],
  ["ssh://jul%40ius@example.com:2022/", "", ""],
  ["SSH://bad%zz@example.com", "", ""],
  ["jul%40ius@example.com", "", ""],
  ["@devbox", "", ""],
  ["user@", "", ""],
  ["a@b@c", "", ""],
  ["host:abc", "", ""],
  [":22", "", ""],
];

const failures = [
  "julius@100.65.180.100: Permission denied (publickey,password,keyboard-interactive).",
  "Permission denied (publickey).",
  "Permission denied (gssapi-with-mic).",
  "Connection timed out",
  "mkdir: Permission denied",
  "Received disconnect: Too many authentication failures",
  "Authentication failed.",
  "sign_and_send_pubkey: signing failed for ED25519 key from agent: agent refused operation\nPermission denied (publickey).",
  "sign_and_send_pubkey: signing failed: communication with agent failed",
  "sign_and_send_pubkey: signing failed: error in libcrypto",
];

const hostKeyCases = [];
for (const platform of ["linux", "win32"]) {
  for (const [target, hostSpec] of [
    [{ port: null }, "devbox"],
    [{ port: 2222 }, "julius@devbox"],
    [{ port: null }, "-odd name's"],
  ]) {
    for (const stderr of [
      "Host key verification failed.\r\n",
      "@ WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED! @\nHost key verification failed.\n",
    ]) {
      const message = hostKey.hostKeyVerificationMessage({ target, hostSpec, stderr, platform });
      hostKeyCases.push({ platform, port: target.port, hostSpec, stderr, message });
    }
  }
}

fs.writeFileSync(
  path.join(here, "parity.json"),
  `${JSON.stringify(
    {
      discovery,
      manual: manualInputs.map((input) => {
        const [host, username, port] = input;
        const result = run(() => manual.parseManualDesktopSshTarget({ host, username, port }));
        return {
          input,
          ...result,
          ...(result.ok ? { shown: row.formatDesktopSshTarget(result.ok) } : {}),
        };
      }),
      resolve: [
        "hostname devbox.example.com\nuser julius\nport 2222\n",
        "user root\r\nhostname 10.0.0.1\r\nport 22\r\nidentityfile ~/.ssh/a\r\nidentityfile ~/.ssh/b\r\n",
        "",
      ].map((stdout) => ({ stdout, target: command.parseSshResolveOutput("devbox", stdout) })),
      failures: failures.map((text) => ({
        text,
        auth: auth.isSshAuthFailure(new Error(text)),
        agent: auth.isSshAgentSigningFailure(new Error(text)),
      })),
      hostKey: hostKeyCases,
    },
    null,
    1,
  )}\n`,
);
fs.rmSync(scratch, { recursive: true, force: true });
