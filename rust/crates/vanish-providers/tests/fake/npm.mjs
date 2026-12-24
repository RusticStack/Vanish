// Stands in for npm. The file FAKE_NPM names says which version of every package is the newest, and
// whether installations fail. An installation changes the version of the fake codex.
import { appendFileSync, readFileSync, writeFileSync } from "node:fs";

const words = process.argv.slice(2);
const { FAKE_CODEX, FAKE_LOG, FAKE_NPM } = process.env;
appendFileSync(FAKE_LOG, `npm ${words.join(" ")}\n`);
const { latest, fails } = JSON.parse(readFileSync(FAKE_NPM, "utf8"));
const codex = JSON.parse(readFileSync(FAKE_CODEX, "utf8"));
const current = /\d+\.\d+\.\d+/.exec(codex.versionOutput ?? "0.179.0")[0];
const name = words.map((word) => /^(@[^@]+)/.exec(word)?.[1]).find(Boolean);
const say = (value) => console.log(JSON.stringify(value));

if (words[0] === "view") say(latest);
else if (words[0] === "ls") say({ dependencies: { [name]: { version: current } } });
else if (words[0] === "outdated" && current === latest) say({});
else if (words[0] === "outdated") {
  say({ [name]: { current, wanted: latest, latest } });
  process.exitCode = 1;
} else if (words[0] === "install" && !fails) {
  const userAgent = `vanish/${latest} (test)`;
  writeFileSync(FAKE_CODEX, JSON.stringify({ ...codex, versionOutput: `codex-cli ${latest}\n`, userAgent }));
} else {
  console.error("npm error the disk is full");
  process.exitCode = 1;
}
