// Says which jobs of .github/workflows/test.yml have something to do, as lines for $GITHUB_OUTPUT:
//   node .github/affected.mjs [<commit>]
// That is what changed since the commit and whatever uses it. Without a commit it is everything.
import { execFileSync, spawnSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";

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

/** The crates of a workspace with those of ours that they use, and that only their tests use. */
const crates = (folder) =>
  JSON.parse(run("cargo", ["metadata", "--no-deps", "--format-version", "1"], folder)).packages.map(({ name, dependencies }) => {
    const ours = (dev) => dependencies.filter((other) => other.path && (other.kind === "dev") === dev).map((other) => other.name);
    return { name, uses: ours(false), testsUse: ours(true) };
  });

export function affected(changes, rust, native) {
  const files = changes ?? [];
  const changed = (pattern) => files.some((file) => pattern.test(file));
  const all =
    changes === null ||
    changed(/^(\.github\/(?!workflows\/(release|startup)\.yml$|affected\.test\.mjs$)|\.cargo\/|\.gitattributes$|rust-toolchain\.toml$|rust\/(\.config\/|Cargo\.|clippy\.toml$))/);

  const names = rust.map(({ name }) => name);
  // The benchmark fixture is tested with the client, but nothing links it.
  const fixture = "rust/crates/vanish-client/examples/fake_server.rs";
  const fixtureChanged = files.includes(fixture);
  const changedIn = (name, inTests) => files.some((file) => file !== fixture &&
    file.startsWith(`rust/crates/${name}/`) && file.startsWith(`rust/crates/${name}/tests/`) === inTests);

  const cratesChanged = new Set(names.filter((name) => all || changedIn(name, false)));
  // What crates read from outside their folders.
  if (changed(/^skills\//)) cratesChanged.add("vanish-mcp").add("vanish-workflows");
  if (changed(/^app\/nsh\.json$/)) cratesChanged.add("vanish-server");
  const isAffected = (name) => cratesChanged.has(name);
  for (let before; before !== cratesChanged.size; ) {
    before = cratesChanged.size;
    for (const { name, uses } of rust) if (uses.some(isAffected)) cratesChanged.add(name);
  }
  // Tests matter only to their own crate and to those that name its folder to share a file.
  const testsChanged = names.filter((name) => changedIn(name, true));
  const borrowers = new Set();
  if (!all && testsChanged.length) {
    const pattern = `\\.\\./(${testsChanged.join("|")})["/]`;
    const result = spawnSync("git", ["grep", "-lzE", pattern, "--", "rust/crates/*/*.rs"], { encoding: "utf8" });
    if (result.status !== 0 && result.status !== 1) throw result.error ?? new Error(result.stderr);
    for (const file of result.stdout.split("\0")) if (file) borrowers.add(file.split("/")[2]);
  }
  const tested = rust
    .filter(({ name, testsUse }) => isAffected(name) || testsUse.some(isAffected) || (fixtureChanged && name === "vanish-client") ||
      testsChanged.includes(name) || borrowers.has(name))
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
        claude: packages.includes("-p vanish-claude"),
        arguments: [...packages, ...(count > 1 ? [`--partition slice:${at + 1}/${count}`] : [])].join(" "),
      }));
    }),
  );

  const nativeIsAffected = all || changed(/^app\/ext\/vanish-native\//) || native.uses.some(isAffected);
  // The Windows host links the real module. Keep purely visual edits on the quick screen jobs.
  const hosted = nativeIsAffected ||
    changed(/^app\/(App\.tsx$|nsh\.(json|lock)$|tsconfig\.json$|scripts\/(mirror\/|screens-test)|src\/(fixtures\/|features\/chat\/|shell\/(live|instance)\.ts$))/) ||
    files.some((path) => /^app\/src\/.*\.tsx?$/.test(path) && (!existsSync(path) || readFileSync(path, "utf8").includes('"vanish-native"')));
  return {
    rust: JSON.stringify(jobs),
    clippy: tested.map((name) => `-p ${name}`).join(" "),
    native: nativeIsAffected,
    hosted,
    screens: all || changed(/^app\/(?!ext\/|android\/|scripts\/|.*\.md$)|^app\/scripts\/(mirror\/|screens-test)/),
    harness: all || fixtureChanged || files.includes("rust/crates/vanish-client/tests/fixtures/thread-projection.json") ||
      changed(/^(\.github\/(workflows\/startup\.yml|affected\.test\.mjs)$|app\/scripts\/(measure\/|(?:runner-profile|package)\.mjs$))/) ||
      changed(/^app\/(App\.tsx|nsh\.json|ext\/vanish-native\/src\/lib\.rs|src\/(shell\/(Shell\.tsx|settings\.ts)|features\/(sidebar\/(index|thread-row)|composer\/field|chat\/index)\.tsx))$/),
    setup: all || changed(/^(setup\/|app\/scripts\/(install\.sh|(?:runner-profile|package|release|release-files(?:\.test)?|version)\.mjs)$)/),
  };
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const [since] = process.argv.slice(2);
  const files = since
    ? run("git", ["diff", "--name-only", "--no-renames", "-z", since, "HEAD"])
        .split("\0")
        .filter((file) => file && !/README\.md$/.test(file))
    : null;
  const answers = affected(files, crates("rust"), crates("app/ext/vanish-native")[0]);
  for (const [name, answer] of Object.entries(answers)) console.log(`${name}=${answer}`);
}
