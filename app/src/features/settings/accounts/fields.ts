// The settings each vendor's program takes, as the page shows them. The keys are those of
// the provider settings in vanish-contracts and vanish-providers.
import type { Provider } from "../../../shell/api";

interface ConfigField {
  key: string;
  label: string;
  description: string;
  placeholder?: string;
  control: "text" | "secret" | "select";
  options?: readonly { value: string; label: string }[];
  /** Shown only while another field has one of these values, or while it still holds one itself. */
  visibleWhen?: { key: string; values: readonly string[] };
  /** Why a value is refused, or null. */
  check?: (value: string) => string | null;
}

const idleCompaction = [
  { value: "default", label: "Use default" },
  { value: "onReturn", label: "When you return" },
  { value: "beforeCacheExpires", label: "Before the cache expires (beta)" },
  { value: "off", label: "Never" },
];

export const idleCompactionModes = idleCompaction.slice(1);

const configFields: Record<Provider, readonly ConfigField[]> = {
  claude: [
    { key: "binaryPath", label: "Program path", description: "The Claude Code program this account uses.", placeholder: "claude", control: "text" },
    { key: "homePath", label: "Account folder", description: "Claude Code keeps this account's sign-in and history here (CLAUDE_CONFIG_DIR).", placeholder: "~/.claude", control: "text" },
    {
      key: "autoCompactWindow",
      label: "Auto-compact after",
      description: "Compact after 100,000 to 1,000,000 tokens. Leave empty for Claude's default.",
      placeholder: "e.g. 300000",
      control: "text",
      check: (value) => (/^(?:|[1-9]\d{5}|1000000)$/.test(value) ? null : "Enter a number from 100000 to 1000000."),
    },
    { key: "idleCompaction", label: "Compact idle threads", description: "When to compact an idle thread over 200,000 tokens.", control: "select", options: idleCompaction },
    { key: "launchArgs", label: "Launch arguments", description: "Extra arguments when a session starts.", placeholder: "e.g. --chrome", control: "text" },
  ],
  codex: [
    { key: "binaryPath", label: "Program path", description: "The Codex program this account uses.", placeholder: "codex", control: "text" },
    { key: "homePath", label: "Shared folder", description: "Codex keeps its settings and history here (CODEX_HOME).", placeholder: "~/.codex", control: "text" },
    { key: "shadowHomePath", label: "Account folder", description: "Only this account's sign-in. History stays in the shared folder, so chats can go on with another account.", placeholder: "Same as the shared folder", control: "text" },
    { key: "launchArgs", label: "Launch arguments", description: "Extra arguments when a session starts.", control: "text" },
  ],
  devin: [
    { key: "binaryPath", label: "Program path", description: "Vanish starts this program with the acp command.", placeholder: "devin", control: "text" },
  ],
  grok: [
    { key: "binaryPath", label: "Program path", description: "Choose the grok CLI. The grok-build command opens the editor.", placeholder: "grok", control: "text" },
  ],
  antigravity: [
    {
      key: "authMethod",
      label: "Sign-in method",
      description: "A Google account uses your plan. An API key and Agent Platform are paid by use.",
      control: "select",
      options: [
        { value: "oauth-personal", label: "Google account" },
        { value: "gemini-api-key", label: "Gemini API key" },
        { value: "agent-platform", label: "Agent Platform (Vertex AI)" },
      ],
    },
    { key: "apiKey", label: "API key", description: "A Gemini or Vertex AI express key. Kept in the server's secret store.", placeholder: "Optional", control: "secret", visibleWhen: { key: "authMethod", values: ["gemini-api-key", "agent-platform"] } },
    { key: "gcpProject", label: "GCP project", description: "Needed for Agent Platform without a key.", placeholder: "my-project-id", control: "text", visibleWhen: { key: "authMethod", values: ["agent-platform"] } },
    { key: "gcpLocation", label: "GCP location", description: "Region for Agent Platform.", placeholder: "us-central1", control: "text", visibleWhen: { key: "authMethod", values: ["agent-platform"] } },
    { key: "binaryPath", label: "Program path", description: "Leave empty to find it automatically.", placeholder: "Automatic", control: "text" },
  ],
};

/** An unset select shows, and acts as, its first option. */
export const fieldValue = (field: ConfigField, config: Readonly<Record<string, string>>) =>
  config[field.key] || (field.control === "select" ? (field.options?.[0]?.value ?? "") : "");

/** A field that no longer applies stays while it holds a value, so that it can be cleared. */
export function visibleFields(provider: Provider, config: Readonly<Record<string, string>>) {
  const fields = configFields[provider];
  return fields.filter((field) => {
    const rule = field.visibleWhen;
    if (!rule || config[field.key]) return true;
    const other = fields.find((candidate) => candidate.key === rule.key);
    return other !== undefined && rule.values.includes(fieldValue(other, config));
  });
}
