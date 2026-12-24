// Invented repositories behind the invented projects, for tests and pictures.
import { host, Storage } from "nsh";
import { Git, type GitSample, type SampleBranch, type SampleChat, type SampleFile, type SampleRepository } from "vanish-native";

const SERVER = "local";
const NOW = Date.UTC(2026, 11, 23, 12, 0, 0);
export const QUEUE = "C:/work/worktrees/harbor-api/refactor-queue";
export const HARBOR = "C:/work/harbor-api";

const file = (path: string, insertions: number, deletions: number): SampleFile => ({ path, insertions, deletions });
const local = (name: string, worktree: string | null = null): SampleBranch => ({ name, remote: false, worktree });
const remote = (name: string): SampleBranch => ({ name: `origin/${name}`, remote: true });

const topics = ["upload-retry", "route-limits", "audit-log", "email-digest", "search-index", "session-store", "webhook-signing", "csv-export", "health-check", "image-cache"];
const branches: SampleBranch[] = [
  local("main"),
  local("refactor/queue", QUEUE),
  local("release/2.4"),
  local("fix/upload-timeout"),
  ...topics.map((topic) => local(`feature/${topic}`)),
  remote("main"),
  remote("feature/new-billing"),
  remote("release/2.3"),
  ...topics.flatMap((topic) => Array.from({ length: 12 }, (_, index) => remote(`archive/${topic}-${index + 1}`))),
];

export const repository = (folder: string, rest: Partial<SampleRepository> = {}): SampleRepository => ({
  server: SERVER,
  folder,
  repository: true,
  branch: "main",
  defaultBranch: "main",
  origin: true,
  upstream: true,
  ahead: 0,
  behind: 0,
  files: [],
  insertions: 0,
  deletions: 0,
  branches: [local("main")],
  ...rest,
});

const chat = (thread: string, project: string, rest: Partial<SampleChat> = {}): SampleChat => ({ server: SERVER, thread, project, branch: "main", running: false, ran: true, updatedAt: NOW, ...rest });

const start: GitSample = {
  repositories: [
    repository(HARBOR, { branches }),
    repository(QUEUE, {
      branch: "refactor/queue",
      branches,
      files: [
        // The same files the invented tree and diff have.
        file("docs/notes.md", 2, 1),
        file("src/routes/berths.ts", 5, 0),
        file("src/routes/vessels.ts", 3, 0),
      ],
    }),
    repository("C:/work/paper-lantern", { ahead: 1, branches: [local("main"), local("fix/sidebar"), remote("main"), remote("next")] }),
    repository("C:/work/orchard", { origin: false, upstream: false, files: [file("seed/orchards.sql", 140, 0), file("src/seed.ts", 22, 5)] }),
    repository("C:/work/scratch", { repository: false, branch: null, origin: false, upstream: false }),
  ],
  chats: [
    chat("queue", "harbor", { worktree: QUEUE, branch: "refactor/queue" }),
    chat("flaky", "harbor", { running: true, updatedAt: NOW - 1 }),
    chat("limits", "harbor", { running: true, updatedAt: NOW - 2 }),
    chat("theme", "lantern"),
    chat("docs", "lantern", { updatedAt: NOW - 3 }),
    chat("seed", "orchard"),
    chat("notes", "scratch", { branch: null }),
  ],
  projects: [
    { server: SERVER, project: "harbor", folder: HARBOR, repositories: [], worktreeByDefault: false, fromOriginByDefault: true, commands: [] },
    { server: SERVER, project: "lantern", folder: "C:/work/paper-lantern", repositories: [], worktreeByDefault: false, fromOriginByDefault: true, commands: [] },
    { server: SERVER, project: "orchard", folder: "C:/work/orchard", repositories: [], worktreeByDefault: false, fromOriginByDefault: true, commands: [] },
    // Where a chat without a project works.
    { server: SERVER, project: "scratch", folder: "C:/work/scratch", repositories: [], worktreeByDefault: false, fromOriginByDefault: true, scratch: true, commands: [] },
  ],
};

const SENT = "fixture.git.sent";
export type GitFixtureChange = GitSample | { sent: true };

export function startGitFixture() {
  Git.sample(start);
}

// A test changes the repositories, or asks for the commands that went out since it last asked.
host.on("git", (data) => {
  const change = data as GitFixtureChange;
  if ("sent" in change) void Storage.setItem(SENT, Git.sent());
  else Git.sample(change);
});
