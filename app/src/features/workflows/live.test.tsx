// Workflows on a real server: a file written in the app runs by itself, asks, and goes on with the
// answer. Without a server it is skipped, as a plain `nsh test` has none.
import { open, test } from "nsh/test";
import { Live } from "vanish-native";

const live = Live.fixtures() ? test.skip : test;

// Every bracket ends on its line: the editor indents and closes what is typed.
const FILE = `name: greet
version: 1
title: Greet the world
on: { every: 1m }
concurrency: 1
steps: [{ id: look, run: echo looked-around }, { id: ok, ask: "Say hello?", choices: [yes, { value: no, require_reason: true }] }, { id: hello, run: [cmd, /c, "echo said \${{ steps.ok.output.choice }}"] }]`;

live(
  "a file written here runs, asks and goes on with the answer",
  async () => {
    const app = await open("../../../App.tsx", { platform: "windows", width: 1360, height: 860, storage: { "vanish.settings": JSON.stringify({ introSeen: true }) } });
    await app.openWithUrl("vanish://workflows");
    await app.waitFor("No workflow runs yet", { timeout: 30_000 });
    await app.press("role:button[Definitions] >> nth=0");
    await app.press("role:button[New file]");
    await app.type("label:File name", "greet");
    await app.keyboard.press("enter");
    await app.waitFor("Unsaved changes", { timeout: 30_000 });

    // A mistake is told with its line, and the file is not taken.
    await app.clear("label:Contents of greet.yaml");
    await app.type("label:Contents of greet.yaml", FILE.replace("Say hello?\"", "Say hello?\", kind: [1"));
    await app.press("role:button[Save]");
    await app.waitFor("Not saved. Nothing changed on the server.", { timeout: 30_000 });
    console.log("PROBLEM", app.texts().filter((text) => /^Line \d+:/.test(text)).join(" | "));

    // Create without a trigger. The run below requires a checked edit of this file.
    await app.clear("label:Contents of greet.yaml");
    await app.type("label:Contents of greet.yaml", FILE.replace("on: { every: 1m }\n", ""));
    await app.press("role:button[Save]");
    await app.waitFor("Saved and running", { timeout: 30_000 });

    await app.clear("label:Contents of greet.yaml");
    await app.type("label:Contents of greet.yaml", FILE);
    await app.press("role:button[Save]");
    await app.waitFor("Saved and running", { timeout: 30_000 });

    await app.press("Workflows");
    await app.press("role:tab[Needs you]");
    await app.waitFor("Say hello?", { timeout: 120_000 });
    await app.keyboard.press("1");
    await app.keyboard.press("enter");
    await app.press("role:tab[All runs]");
    await app.press("role:button[/^Greet the world, /]");
    await app.waitUntil(() => app.texts().some((text) => text.includes("said yes")) || app.count("role:button[/^hello, said yes/]") > 0, { timeout: 60_000 });
    console.log("RUN", app.texts().slice(0, 80).join(" | "));
  },
  300_000,
);
