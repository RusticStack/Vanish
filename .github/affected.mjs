// Says which jobs of .github/workflows/test.yml have something to do, as lines for $GITHUB_OUTPUT:
//   node .github/affected.mjs [<commit>]
// That is what changed since the commit and whatever uses it. Without a commit it is everything.
import { execFileSync, spawnSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";

// Crates whose tests run on one computer, so that all take about as long. Those named nowhere are "rest".
const PARTS = {
  core: ["vanish-core", "vanish-contracts"],
  git: ["vanish-git"],
  server: ["vanish-server"],
  agents: ["vanish-mcp", "vanish-providers", "vanish-textgen", "vanish-peers", "vanish-projects"],
};
// What takes Windows long is spread over several computers. The tests of vanish-git start git
// thousands of times, those of vanish-core write to many databases.
const SPLIT = { "git windows-2025": 3, "core windows-2025": 3 };

const run = (program, args, cwd) => execFileSync(program, args, { cwd, encoding: "utf8", maxBuffer: 1 << 28 });
const [since] = process.argv.slice(2);
const files = since
  ? run("git", ["diff", "--name-only", "--no-renames", "-z", since, "HEAD"])
      .split("\0")
      .filter((file) => file && !/README\.md$/.test(file))
  : [];
const changed = (pattern) => files.some((file) => pattern.test(file));
const all =
  !since ||
  changed(/^(\.github\/(?!workflows\/release)|\.cargo\/|\.gitattributes$|rust-toolchain\.toml$|rust\/(\.config\/|Cargo\.|clippy\.toml$))/);

/** The crates of a workspace with those of ours that they use, and that only their tests use. */
const crates = (folder) =>
  JSON.parse(run("cargo", ["metadata", "--no-deps", "--format-version", "1"], folder)).packages.map(({ name, dependencies }) => {
    const ours = (dev) => dependencies.filter((other) => other.path && (other.kind === "dev") === dev).map((other) => other.name);
    return { name, uses: ours(false), testsUse: ours(true) };
  });
const rust = crates("rust");
const [native] = crates("app/ext/vanish-native");

const names = rust.map(({ name }) => name);
const changedIn = (name, inTests) => files.some((file) => file.startsWith(`rust/crates/${name}/`) && file.startsWith(`rust/crates/${name}/tests/`) === inTests);

const affected = new Set(names.filter((name) => all || changedIn(name, false)));
// What crates read from outside their folders.
if (changed(/^skills\//)) affected.add("vanish-mcp").add("vanish-workflows");
if (changed(/^app\/nsh\.json$/)) affected.add("vanish-server");
const isAffected = (name) => affected.has(name);
for (let before; before !== affected.size; ) {
  before = affected.size;
  for (const { name, uses } of rust) if (uses.some(isAffected)) affected.add(name);
}
// Tests matter only to their own crate and to those that name its folder to share a file.
const testsChanged = names.filter((name) => changedIn(name, true));
const borrows = (name, other) => spawnSync("git", ["grep", "-qE", `\\.\\./${other}["/]`, "--", `rust/crates/${name}/*.rs`]).status === 0;
const tested = rust
  .filter(({ name, testsUse }) => isAffected(name) || testsUse.some(isAffected) || testsChanged.some((other) => other === name || borrows(name, other)))
  .map(({ name }) => name);

const placed = Object.values(PARTS).flat();
const parts = Object.entries({ ...PARTS, rest: tested.filter((name) => !placed.includes(name)) });
const jobs = ["windows-2025", "ubuntu-24.04"].flatMap((os) =>
  parts.flatMap(([part, members]) => {
    const packages = members.filter((name) => tested.includes(name)).map((name) => `-p ${name}`);
    if (!packages.length) return [];
    const count = SPLIT[`${part} ${os}`] ?? 1;
    return Array.from({ length: count }, (_, at) => ({
      name: count > 1 ? `${part} ${at + 1}` : part,
      os,
      part,
      arguments: [...packages, ...(count > 1 ? [`--partition slice:${at + 1}/${count}`] : [])].join(" "),
    }));
  }),
);

const nativeIsAffected = all || changed(/^app\/ext\/vanish-native\//) || native.uses.some(isAffected);
// The Windows host links the real module. Keep purely visual edits on the quick screen jobs.
const hosted = nativeIsAffected ||
  changed(/^app\/(App\.tsx$|nsh\.(json|lock)$|tsconfig\.json$|scripts\/(mirror\/|screens-test)|src\/(fixtures\/|features\/chat\/|shell\/(live|instance)\.ts$))/) ||
  files.some((path) => /^app\/src\/.*\.tsx?$/.test(path) && (!existsSync(path) || readFileSync(path, "utf8").includes('"vanish-native"')));
const answers = {
  rust: JSON.stringify(jobs),
  clippy: tested.map((name) => `-p ${name}`).join(" "),
  native: nativeIsAffected,
  hosted,
  screens: all || changed(/^app\/(?!ext\/|android\/|scripts\/|.*\.md$)|^app\/scripts\/(mirror\/|screens-test)/),
  setup: all || changed(/^(setup\/|app\/scripts\/(install\.sh|(?:package|release|release-files(?:\.test)?|version)\.mjs)$)/),
};
for (const [name, answer] of Object.entries(answers)) console.log(`${name}=${answer}`);
