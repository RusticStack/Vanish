import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { runnerProfile } from "../runner-profile.mjs";
import { copy, original, probes } from "./copy.mjs";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "../../..");
const git = (...args) => execFileSync("git", args, { cwd: root, encoding: "utf8" });
const head = git("rev-parse", "HEAD").trim();

function checkMarkers(read, commit) {
  const native = read("ext/vanish-native/src/lib.rs");
  assert.equal(native.split("session marker {marker_us} us, measurement build " + commit).length, 2);
  assert.match(native, /fn measure_revision\(/);
  assert.match(read("App.tsx"), /Diagnostics\.measureChat\(\)/);
  assert.match(read("src/features/sidebar/thread-row.tsx"), /measuredRow\(\(\) =>/);
  assert.match(read("src/features/chat/index.tsx"), /measuredChat\(view\.state, view\.feed\)/);
  assert.match(read("src/features/composer/field.tsx"), /measure\.placed\(bounds/);
  assert.match(read("src/features/composer/field.tsx"), /measure\.accepted\(\)/);
  const events = read("measure.ts");
  assert.match(events, /Diagnostics\.measureRevision\(\)/);
  assert.match(events, /chat message loaded/);
  assert.match(events, /typing finished/);
  const fixture = JSON.parse(readFileSync(join(root, "rust/crates/vanish-client/tests/fixtures/thread-projection.json"), "utf8"));
  const prompt = fixture.messages.find((message) => message.role === "user");
  assert.ok(events.includes(`feed.text("${prompt.id}") !== "${prompt.text}"`));
}

test("the selected app gets all probes, an isolated identity and no registered links", (t) => {
  const target = mkdtempSync(join(tmpdir(), "Vanish measure "));
  t.after(() => rmSync(target, { recursive: true, force: true }));
  assert.throws(() => copy(target, undefined, "wrong commit"), /Expected wrong commit/);
  assert.equal(copy(target), head);
  const read = (file) => readFileSync(join(target, file), "utf8");
  checkMarkers(read, head);
  const config = JSON.parse(read("nsh.json"));
  assert.ok(config.id.endsWith(".measure"));
  assert.equal(config.window.activate, false);
  assert.equal(config.singleInstance, false);
  assert.equal(config.schemes, undefined);
  assert.throws(() => copy(target), /empty folder/);
});

test("the pinned desktop accepts the same probes, including the older composer and marker", () => {
  const files = new Map();
  probes(true, original, (file) => git("show", `${original}:app/${file}`), (file, source) => files.set(file, source));
  checkMarkers((file) => files.get(file), original);
});

test("runner flags match shipping defaults and retain effective overrides", () => {
  const flags = {
    CARGO_PROFILE_RUNNER_LTO: "thin",
    CARGO_PROFILE_RUNNER_CODEGEN_UNITS: "16",
    CARGO_PROFILE_RUNNER_TRIM_PATHS: "object",
  };
  assert.deepEqual(runnerProfile({}), flags);
  const override = { ...flags, CARGO_PROFILE_RUNNER_CODEGEN_UNITS: "8" };
  assert.deepEqual(runnerProfile({ ...override, PATH: "private" }), override);
});
