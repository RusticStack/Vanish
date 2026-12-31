import assert from "node:assert/strict";
import { test } from "node:test";
import { affected } from "./affected.mjs";

// One crate in each partition, plus two sharing the last one.
const rust = ["core", "git", "server", "projects", "client", "claude"].map((name) => ({
  name: "vanish-" + name, uses: [], testsUse: [],
}));
const native = { uses: ["vanish-client"] };

for (const [file, expected] of [
  ["app/scripts/measure/run.ps1", ["harness"]],
  ["app/scripts/measure/events.ts", ["harness"]],
  [".github/workflows/startup.yml", ["harness"]],
  [".github/affected.test.mjs", ["harness"]],
  [".github/workflows/release.yml", []],
  ["app/scripts/runner-profile.mjs", ["harness", "setup"]],
  ["app/scripts/package.mjs", ["harness", "setup"]],
  ["rust/crates/vanish-client/examples/fake_server.rs", ["rust", "clippy", "harness"]],
  ["rust/crates/vanish-client/src/client.rs", ["rust", "clippy", "native", "hosted"]],
  ["app/App.tsx", ["hosted", "screens", "harness"]],
  ["app/theme.json", ["screens"]],
  [".github/actions/rust/action.yml", ["rust", "clippy", "native", "hosted", "screens", "harness", "setup"]],
  [".github/workflows/test.yml", ["rust", "clippy", "native", "hosted", "screens", "harness", "setup"]],
]) {
  test(file, () => {
    const jobs = affected([file], rust, native);
    assert.deepEqual(Object.keys(jobs).filter((key) => jobs[key] && jobs[key] !== "[]"), expected);
  });
}

test("a harness edit beside a real change keeps both checks", () => {
  const jobs = affected([".github/workflows/startup.yml", "app/theme.json"], rust, native);
  assert.ok(jobs.harness && jobs.screens);
});

test("shared Rust test data selects the crates using either fixture", () => {
  const crates = ["assets", "office", "core", "github", "server", "git"].map((name) => ({
    name: "vanish-" + name, uses: [], testsUse: [],
  }));
  const result = affected([
    "rust/crates/vanish-github/tests/common/mod.rs",
    "rust/crates/vanish-office/tests/hello.docx",
  ], crates, native);
  assert.equal(result.clippy, "-p vanish-assets -p vanish-office -p vanish-core -p vanish-github -p vanish-server");
  assert.equal(result.native, false);
});

for (const [files, count] of [
  [null, 2],
  [["rust/crates/vanish-client/src/client.rs"], 0],
  [["rust/crates/vanish-claude/worker/worker.mjs"], 2],
]) {
  test(`Claude worker installs for ${files ?? "all crates"}`, () => {
    const jobs = JSON.parse(affected(files, rust, native).rust);
    assert.ok(jobs.length > 0);
    assert.equal(jobs.filter((job) => job.claude).length, count);
    for (const job of jobs) assert.equal(job.claude, job.arguments.split(" ").includes("vanish-claude"));
  });
}
