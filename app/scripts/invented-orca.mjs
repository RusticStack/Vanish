// Writes an invented Orca with projects, accounts, a server and chats below a folder:
//   node scripts/invented-orca.mjs <folder> [chats]
// The folder's `home` is the home folder of the invented user, `work` has the projects.
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { DatabaseSync } from "node:sqlite";

const root = resolve(process.argv[2]);
const count = Number(process.argv[3] ?? 6);
const home = join(root, "home");
const orca = process.platform === "win32" ? join(home, "AppData/Roaming/orca") : join(home, ".config/orca");
const put = (path, text) => {
  mkdirSync(dirname(path), { recursive: true });
  writeFileSync(path, text);
};
const lines = (records) => records.map((record) => `${JSON.stringify(record)}\n`).join("");

const projects = ["lantern", "orchard", "harbor-api"].map((name) => ({ name, path: join(root, "work", name) }));
for (const { path } of projects) mkdirSync(join(path, ".git"), { recursive: true });

put(join(orca, "orca-profile-index.json"), JSON.stringify({ activeProfileId: "local-default" }));
mkdirSync(join(orca, "profiles/local-default"), { recursive: true });
const profile = new DatabaseSync(join(orca, "profiles/local-default/profile-state.db"));
profile.exec(`CREATE TABLE profile_state_documents(domain TEXT PRIMARY KEY, payload TEXT, revision INTEGER);
  CREATE TABLE profile_state_document_parts_meta(domain TEXT PRIMARY KEY, legacy_revision INTEGER);
  CREATE TABLE profile_state_document_parts(domain TEXT, part_key TEXT, payload TEXT, ordinal INTEGER);`);
const insert = profile.prepare("INSERT INTO profile_state_documents VALUES (?, ?, 1)");
insert.run("repos", JSON.stringify(projects.map(({ name, path }, index) => ({ id: `r${index}`, path, displayName: name, kind: "git" }))));
insert.run("settings", JSON.stringify({ claudeManagedAccounts: [{ id: "a1", email: "ada@harbor.example", managedAuthRuntime: "host" }], activeClaudeManagedAccountId: "a1" }));
insert.run("sshTargets", JSON.stringify([{ id: "s1", label: "build", host: "build.harbor.example", port: 2222, username: "ada" }]));
insert.run("worktreeMeta", "{}");
profile.close();
mkdirSync(join(orca, "claude-profiles/a1/home"), { recursive: true });

// One of three chats is one of Codex; the first one is open in another program: this one.
for (let index = 0; index < count; index += 1) {
  const { name, path } = projects[index % projects.length];
  const id = `00000000-0000-4000-8000-${String(index).padStart(12, "0")}`;
  const request = `Chat ${index + 1} about ${name}`;
  if (index % 3 === 2) {
    put(
      join(home, `.codex/sessions/2026/01/02/rollout-2026-01-02T03-04-05-${id}.jsonl`),
      lines([
        { type: "session_meta", payload: { id, cwd: path, thread_source: "user" } },
        { type: "event_msg", payload: { type: "user_message", message: request } },
        { type: "response_item", payload: { type: "message", role: "assistant", content: [{ type: "output_text", text: "Done." }] } },
      ]),
    );
    continue;
  }
  put(
    join(home, `.claude/projects/${name}/${id}.jsonl`),
    lines([
      { type: "user", sessionId: id, cwd: path, message: { content: request } },
      { type: "assistant", sessionId: id, message: { model: "claude-invented", content: "Done." } },
    ]),
  );
  if (index === 0) put(join(home, ".claude/sessions/1.json"), JSON.stringify({ pid: Number(process.env.OPEN_IN ?? process.ppid), sessionId: id }));
}
console.log(orca);
