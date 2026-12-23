// Writes settings-secrets.json from the TypeScript functions that move secrets out of settings:
//   VANISH_REPO=C:/path/to/repo node tests/fixtures/generate-settings.mjs
import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const repo = process.env.VANISH_REPO ?? fileURLToPath(new URL("../../../../../", import.meta.url));
const load = (path) => import(pathToFileURL(join(repo, "apps/server/src", path)).href);
const secrets = await load("settingsSecrets.ts");
const mcp = await load("mcpServerSecrets.ts");

const R = secrets.SECRET_REDACTED;
const ref = (provider, reference) => ({ provider, reference });
const variable = (name, value, extra = {}) => ({ name, value, sensitive: true, ...extra });
const current = {
  secretProviders: { vault: { kind: "x" }, gone: { kind: "x" } },
  providerInstances: {
    codex: {
      driver: "codex",
      config: { binaryPath: "codex" },
      environment: [
        variable("TOKEN", "typed"),
        variable("KEPT", "", { valueRedacted: true }),
        { name: "PLAIN", value: "shown", sensitive: false },
        variable("REF", ref("gone", "a/b")),
      ],
    },
    "anti g": { driver: "antigravity", config: { apiKey: "sk-anti" }, environment: [] },
  },
  sourceControlHosts: {
    github: {
      hosts: "github.com",
      tokens: { "GitHub.com ": "ghp_1", "ghe.example": ref("gone", "gh") },
      signIns: { "github.com": R },
    },
  },
  usageLimitSources: { one: { kind: "http", url: "https://a.example/x/", managementKey: R } },
  textGenerators: {
    local: { kind: "openai", baseUrl: "https://llm.example/v1", apiKey: R },
    vaulted: { kind: "openai", baseUrl: "https://llm.example/v1", apiKey: ref("vault", "k") },
  },
  easDeviceHosts: [{ id: "eas", accessToken: "expo" }],
  simlockDeviceHosts: [{ id: "sim", gatewayUrl: "https://gw.example", agentToken: R }],
  mcpServers: {
    web: {
      enabled: true,
      transport: {
        type: "http",
        url: "https://mcp.example",
        headers: [variable("Authorization", "Bearer 1"), variable("Old", "", { valueRedacted: true })],
        oauth: { clientSecret: { value: "", sensitive: true, valueRedacted: true } },
      },
    },
    shell: {
      enabled: true,
      transport: {
        type: "stdio",
        command: "x",
        env: [variable("A", "", { valueRedacted: true }), { name: "B", value: "b", sensitive: false }],
      },
    },
  },
  projectSettingsOverrides: {
    "proj 1": {
      mcpServers: {
        shell: {
          enabled: true,
          transport: { type: "stdio", command: "y", env: [variable("P", "typed-p")] },
        },
      },
    },
    "proj 2": { defaultAutoPull: true },
  },
};
const next = structuredClone(current);
delete next.secretProviders.gone;
next.usageLimitSources.one.url = "https://b.example/x";
next.textGenerators.local.baseUrl = "https://llm.example:443/v1/";
next.textGenerators.vaulted.baseUrl = "https://elsewhere.example/v1";
next.simlockDeviceHosts[0].gatewayUrl = "https://other.example";
next.mcpServers.web.transport.headers = [
  variable("Authorization", "", { valueRedacted: true }),
  variable("Renamed", "", { valueRedacted: true, storedAs: { server: "web", variable: "Old" } }),
];
delete next.mcpServers.shell;
next.mcpServers["shell 2"] = {
  enabled: true,
  transport: {
    type: "stdio",
    command: "x",
    env: [variable("A", "", { valueRedacted: true, storedAs: { server: "shell", variable: "A" } })],
  },
};

const slots = [];
secrets.mapSettingsSecrets(current, (secret) => (slots.push(secret), secret));
const redact = (settings) =>
  mcp.redactMcpServerSecrets(
    secrets.mapSettingsSecrets(settings, (secret) =>
      secret.sensitive
        ? { value: "", redacted: secret.redacted || secret.value.length > 0 }
        : { value: secret.value, redacted: false },
    ),
  );
const names = mcp.mcpServerSecretNames(current);
const values = new Map(names.map((name, index) => [name, `stored-${index}`]));
const plan = mcp.planMcpServerSecrets(current, next);
const fixture = {
  current,
  next,
  slots,
  redacted: redact(current),
  withoutRemovedProviders: secrets.withoutRemovedSecretProviderReferences(current, next),
  withoutRedirected: secrets.withoutRedirectedSecrets(current, next),
  mcpNames: names,
  mcpMaterialized: mcp.materializeMcpServerSecrets(current, values),
  mcpPlan: plan,
  mcpForgotten: mcp.forgetMissingMcpServerSecrets(current, new Set([names[0]])),
};
writeFileSync(
  fileURLToPath(new URL("settings-secrets.json", import.meta.url)),
  `${JSON.stringify(fixture, null, 1)}\n`,
);
console.log(slots.length, names.length, plan.changes.length);
