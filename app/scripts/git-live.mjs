// Runs GitLive.test.tsx against the real server: node scripts/git-live.mjs <vanish program> <empty folder>
// Bare repositories in that folder stand for the remotes. ONLY names the test to run.
import { existsSync, mkdirSync } from "node:fs";
import { serve, test, world } from "./live-world.mjs";

const [program, folder] = process.argv.slice(2);
if (!program || !folder) throw new Error("git-live.mjs <vanish program> <empty folder>");
const place = world(folder);
const { root, at, git, put } = place;

const lines = (n, word) => Array.from({ length: n }, (_, i) => `${word} ${i + 1}\n`).join("");
/** A repository with one commit, and its bare remote. */
function repository(name, files) {
  const dir = place.repository(name, files);
  const bare = at("remote", `${name.replaceAll("/", "-")}.git`);
  git(root, "clone", "-q", "--bare", dir, bare);
  git(dir, "remote", "add", "origin", bare);
  git(dir, "fetch", "-q");
  git(dir, "branch", "-q", "--set-upstream-to=origin/main", "main");
  return { dir, bare };
}

const harbor = repository("harbor", { "src/a.ts": lines(10, "a"), "src/b.ts": lines(10, "b"), "README.md": lines(3, "read") });
put(harbor.dir, { "src/a.ts": lines(12, "a"), "src/b.ts": lines(9, "b"), "src/new.ts": lines(4, "new") });

const many = repository("many", { "a.txt": "a\n" });
for (let i = 1; i <= 120; i += 1) git(many.dir, "branch", `topic/${i}`);
git(many.dir, "push", "-q", "origin", "main:refs/heads/remote-only");
git(many.dir, "fetch", "-q");

// Another clone pushed something, so this one is behind.
const lantern = repository("lantern", { "a.txt": "a\n" });
const other = at("work", "other");
git(root, "clone", "-q", lantern.bare, other);
put(other, { "b.txt": "b\n" });
git(other, "add", ".");
git(other, "commit", "-qm", "Second");
git(other, "push", "-q");
git(lantern.dir, "fetch", "-q");

const plain = at("work", "plain");
mkdirSync(plain);
put(plain, { "notes.txt": "notes\n" });

// A folder with two repositories in it, one of them changed.
mkdirSync(at("work", "suite"));
repository("suite/web", { "index.html": "web\n" });
repository("suite/docs", { "index.md": "docs\n" });
put(at("work", "suite", "web"), { "index.html": "web\nmore\n" });

const trees = repository("trees", { "a.txt": "a\n" });
const side = at("work", "trees-side");
git(trees.dir, "worktree", "add", "-q", "-b", "side", side);
put(side, { "c.txt": "c\n" });

let code = 1;
const server = await serve(place, program);
try {
  for (const name of ["harbor", "many", "lantern", "plain", "suite", "trees"]) await server.project(name, at("work", name));
  await server.chat("harbor", "harbor", "Work in harbor", { branch: "main" });
  await server.chat("many", "many", "Work with many branches", { branch: "main" });
  await server.chat("lantern", "lantern", "Work in lantern", { branch: "main" });
  await server.chat("plain", "plain", "Work in a plain folder");
  await server.chat("suite", "suite", "Work in several repositories");
  await server.chat("trees", "trees", "Work in trees", { branch: "main" });
  await server.chat("side", "trees", "Work beside trees", { branch: "side", worktree: side });
  code = await test("GitLive.test.tsx", server.url, process.env.ONLY ? ["--filter", process.env.ONLY] : []);

  // What the repositories and their remotes hold in the end.
  const subjects = (dir, branch) => git(dir, "log", "--format=%s", branch).split("\n");
  const end = {
    harbor: { remote: subjects(harbor.bare, "main"), left: git(harbor.dir, "status", "--short", "--branch").split("\n"), committed: git(harbor.dir, "show", "--stat", "--format=", "HEAD").split("\n") },
    lantern: subjects(lantern.dir, "main"),
    plain: existsSync(at("work", "plain", ".git")),
    trees: git(trees.dir, "branch").split("\n"),
  };
  console.log(JSON.stringify(end, null, 1));
} finally {
  await server.stop();
}
process.exit(code);
