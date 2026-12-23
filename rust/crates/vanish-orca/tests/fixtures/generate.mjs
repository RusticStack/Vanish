// Writes transcripts.json: invented transcripts and what the TypeScript parser makes of them.
// Run with Node 26 from any folder: node generate.mjs
import { writeFileSync } from "node:fs";
import { parseAgentSessionTranscript } from "../../../../../apps/server/src/project/AgentSessionScanner.ts";

let clock = 0;
const at = () => new Date(Date.UTC(2026, 0, 2, 3, 0, clock++)).toISOString();
const claude = (type, content, extra = {}) => ({
  type,
  sessionId: "claude-session",
  cwd: "/work/demo",
  timestamp: at(),
  message: { role: type, content, ...(type === "assistant" ? { model: "claude-test" } : {}) },
  ...extra,
});
const meta = (id = "11111111-2222-3333-4444-555555555555") => ({
  type: "session_meta",
  timestamp: at(),
  payload: { id, cwd: "/work/demo", thread_source: "user" },
});
const response = (role, text, turn) => ({
  type: "response_item",
  timestamp: at(),
  payload: {
    type: "message",
    role,
    ...(turn ? { internal_chat_message_metadata_passthrough: { turn_id: turn } } : {}),
    content: Array.isArray(text)
      ? text
      : [{ type: role === "user" ? "input_text" : "output_text", text }],
  },
});
const event = (message) => ({
  type: "event_msg",
  timestamp: at(),
  payload: { type: "user_message", message },
});
const input = (text) => ({ type: "input_text", text });

const reminder =
  "<system-reminder>\nThe user started this session without choosing a project folder, so your working directory is a scratch workspace the app created for it: /work/demo.\n</system-reminder>";
const project = '<project id="chan_demo" type="project">\nInvented context\n</project>';
const plain = "<system-reminder>\nInvented notice\n</system-reminder>";

const cases = {
  "claude-cap": [
    claude("user", "Message 0"),
    ...Array.from({ length: 200 }, (_, i) => claude("assistant", `Message ${i + 1}`)),
    claude("user", "Setup", { isMeta: true }),
    claude("user", "Summary", { isCompactSummary: true }),
    claude("assistant", "Side", { isSidechain: true }),
    claude("assistant", [{ type: "tool_use" }]),
    "not json",
  ],
  "claude-scratch-reminder": [
    claude("user", reminder),
    claude("user", `${reminder}\nCheck the invented case.`),
    claude("user", `${reminder}\r\n    indented();\n    more();`),
    claude("user", "<system-reminder>Quoted by the writer</system-reminder>"),
    claude("assistant", "Done."),
  ],
  "claude-context-title": [
    claude("user", '<project id="chan_demo" type="project">'),
    claude("user", project),
    claude("user", plain),
    claude("user", `${plain}\n${project}\nName the constant.`),
    claude("assistant", "Done."),
  ],
  "claude-ide-title": [
    claude("user", [
      { type: "text", text: "<ide_opened_file>Opened /work/demo/a.ts</ide_opened_file>" },
      { type: "text", text: "<ide_selection>Lines 1 to 2\n\nconst a = 1;</ide_selection>" },
      { type: "text", text: "Rename the invented constant." },
    ]),
    claude("assistant", "Done."),
  ],
  "claude-commands": [
    { type: "ai-title", aiTitle: "Invented login fix" },
    claude("user", "Injected instructions", { isMeta: true }),
    claude("user", [{ type: "text", text: "\n\nFix the invented login\n\n" }]),
    claude("user", [{ type: "tool_result", text: "hidden" }]),
    claude(
      "user",
      "<command-name>/review</command-name>\n<command-message>review</command-message>\n<command-args>the login flow</command-args>",
    ),
    claude("user", "<local-command-stdout>Plan mode on</local-command-stdout>"),
    claude("user", "<bash-input>run-tests</bash-input>"),
    claude("user", "<bash-stdout>1 passed</bash-stdout><bash-stderr></bash-stderr>"),
    claude("user", "<task-notification>\n<status>completed</status>\n</task-notification>"),
    claude("user", "[Request interrupted by user for tool use]"),
    claude("assistant", "Updated it."),
    claude("assistant", "The request failed", {
      message: { model: "<synthetic>", content: "The request failed" },
    }),
  ],
  "claude-queued": [
    claude("user", "Run the invented checks"),
    {
      type: "attachment",
      sessionId: "claude-session",
      timestamp: at(),
      attachment: { type: "queued_command", prompt: "Also tidy up", commandMode: "prompt" },
    },
    {
      type: "attachment",
      sessionId: "claude-session",
      timestamp: at(),
      attachment: { type: "queued_command", prompt: "noise", commandMode: "task-notification" },
    },
    {
      type: "attachment",
      sessionId: "claude-session",
      timestamp: at(),
      attachment: { type: "queued_command", prompt: "report", commandMode: "prompt", isMeta: true },
    },
    claude("assistant", "Both done."),
  ],
  "claude-renamed": [
    claude("user", "First words of the invented chat"),
    claude("assistant", "Sure."),
    { type: "ai-title", aiTitle: "Generated name" },
    { type: "custom-title", customTitle: "My own name" },
  ],
  "claude-long-title": [
    claude("user", `  ${"é👨‍👩‍👧 ".repeat(60)}\nsecond line`),
    claude("assistant", "Sure."),
  ],
  "claude-only-command": [claude("user", "<command-name>/clear</command-name>")],
  "claude-only-failure": [
    claude("user", "Hello"),
    claude("assistant", "Invalid key", {
      message: { model: "<synthetic>", content: "Invalid key" },
    }),
  ],
  "claude-compaction": [
    claude("user", "Summarise"),
    claude("assistant", "Summary."),
    { type: "custom-title", customTitle: "T3 Code (background compaction)" },
  ],
  "claude-command-with-reply": [
    claude("user", "<command-name>/init</command-name>\n<command-message>init</command-message>"),
    claude("assistant", "Initialised."),
  ],
  "codex-shell": [
    meta(),
    response("user", "<user_shell_command>\n<command>\nls\n</command>\n</user_shell_command>"),
    response("user", "<environment_context>\n  <cwd>/work/demo</cwd>\n</environment_context>"),
    response("user", "Fix the invented test"),
  ],
  "codex-image": [
    meta(),
    response("user", [
      input('<image name=[Image #1] path="/work/demo/shot.png">'),
      { type: "input_image", image_url: "data:image/png;base64,AAAA" },
      input("</image>"),
      input("Why is it red?"),
    ]),
  ],
  "codex-review": [
    meta(),
    response("user", "<user_action>\n  <action>review</action>\n</user_action>"),
    response("assistant", "Interrupted."),
    response("user", "Fix the invented test"),
  ],
  "codex-unreadable-image": [
    meta(),
    response("user", [
      input("Codex could not read the local image at `/work/demo/shot.png`: missing"),
      input("Why is it red?"),
    ]),
    event("Why is it red?"),
  ],
  "codex-canonical": [
    meta(),
    response("user", "<environment_context>\n<cwd>/work/demo</cwd>\n</environment_context>", "turn-1"),
    response("user", "# AGENTS.md instructions for /work/demo\n\n<INSTRUCTIONS>\nRules\n</INSTRUCTIONS>", "turn-1"),
    event("Make it look real."),
    response("user", "Make it look real.", "turn-1"),
    response("assistant", "Made it."),
    response("user", "And again", "turn-2"),
    event("And again"),
    response("assistant", "Again done."),
  ],
  "codex-twice": [
    meta(),
    response("user", "continue", "turn-1"),
    event("continue"),
    response("assistant", "One."),
    response("user", "continue", "turn-2"),
    event("continue"),
    response("assistant", "Two."),
    response("user", "only a response", "turn-3"),
    response("assistant", "Three."),
  ],
  "codex-no-user": [meta(), response("assistant", "Nothing was asked.")],
};

const output = Object.entries(cases).map(([name, records]) => {
  const source = name.startsWith("claude") ? "claudeAgent" : "codex";
  const lines = records.map((record) =>
    typeof record === "string" ? record : JSON.stringify(record),
  );
  const thread = parseAgentSessionTranscript({
    contents: lines.join("\n"),
    source,
    providerInstanceId: source,
    fallbackSessionId: "fallback",
    lastActiveAtMs: Date.UTC(2026, 0, 3),
  });
  return { name, source, lines, expected: thread };
});

writeFileSync(new URL("./transcripts.json", import.meta.url), `${JSON.stringify(output, null, 1)}\n`);
console.log(
  output.map((c) => `${c.name}: ${c.expected ? c.expected.messages.length : "none"}`).join("\n"),
);
