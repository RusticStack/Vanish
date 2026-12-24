// Quitting: whether the server of this computer goes on without the window.
import { signal, untracked } from "nsh";
import { Application, currentWindow, Window, windows } from "nsh/desktop";
import type { QuitEffects } from "vanish-native";
import { Button, Dialog, dismissToast, toast } from "../ui";
import { client } from "./client";
import { noteQuitReason } from "./session";
import { setting } from "./settings";

type Agents = "keep" | "stop";

/** What would end with the server, while the user is asked. */
const asking = signal<QuitEffects | null>(null);
let finishing = false;

const WAIT = 1_000;
const nothing: QuitEffects = { unknown: false, service: false, agents: 0, schedules: 0, workflows: 0, watches: 0, devices: 0 };

/** Without a connection to it the server cannot be asked, and what the list shows last counts. */
async function effects(): Promise<QuitEffects> {
  const silent = new Promise<QuitEffects>((done) => setTimeout(() => done({ ...nothing, unknown: true }), WAIT));
  return (await Promise.race([client().quitEffects(), silent])) ?? { ...nothing, agents: untracked(() => client().working()) };
}

/** What to do without asking, or null when only the user can say. */
function decided(ends: QuitEffects): Agents | null {
  // The system started it, not the app.
  if (ends.service) return "keep";
  const choice = untracked(() => setting("agentsOnQuit"));
  if (choice !== "ask") return choice;
  if (ends.unknown) return null;
  return ends.agents + ends.schedules + ends.workflows + ends.watches + ends.devices === 0 ? "stop" : null;
}

async function finish(agents: Agents) {
  if (finishing) return;
  finishing = true;
  asking.set(null);
  try {
    if (agents === "stop") {
      // The server saves for a moment; no window waits for that.
      for (const window of windows()) window.hide();
      await client().stopLocalServer();
    }
  } finally {
    Application.quit();
  }
}

async function request() {
  const main = Window.get("main");
  const ends = await effects();
  const agents = decided(ends);
  if (agents || !main) return void finish(agents ?? "keep");
  main.focus();
  asking.set(ends);
}

const AGAIN = 2_000;
const HINT = "quit-again";
let pressed = 0;

/** With the setting for it, one press of the shortcut only says that a second one quits. */
function firstPress() {
  if (untracked(() => setting("quitShortcut")) !== "twice" || Date.now() - pressed < AGAIN) {
    dismissToast(HINT);
    return false;
  }
  pressed = Date.now();
  Application.cancelQuitRequest();
  toast({ id: HINT, type: "info", title: "Press Ctrl+Q again to quit", timeout: AGAIN });
  return true;
}

// Listened to outside every component, which may be gone by then. The app ends itself, because
// ending the server can take longer than the system waits for a listener of `quit`.
Application.setQuitMode("explicit");
Application.on("quitRequest", () => {
  if (firstPress()) return;
  noteQuitReason("quit asked for by the user or the system");
  void request();
});
Application.on("lastWindowClosed", () => void effects().then((ends) => finish(decided(ends) ?? "keep")));

/** Call once in the main window: closing it asks first when something would stop. */
export function useQuit() {
  const window = currentWindow();
  window.set({ closeOnPress: false });
  // Chats in windows of their own stay open, and the app with them.
  window.on("closePress", () => (windows().length > 1 ? window.close() : void request()));
}

const several = (count: number, one: string, more: string) => (count === 0 ? [] : [count === 1 ? `1 ${one}` : `${count} ${more}`]);

function heading({ agents, unknown }: QuitEffects) {
  if (unknown) return "Something may still be running";
  if (agents === 0) return "Vanish still has something to do";
  return agents === 1 ? "An agent is still working" : `${agents} agents are still working`;
}

function explanation(ends: QuitEffects) {
  if (ends.unknown) return "The server on this computer did not say what it is doing. It can go on without the window.";
  const waiting = [
    ...several(ends.schedules, "scheduled task", "scheduled tasks"),
    ...several(ends.workflows, "workflow run", "workflow runs"),
    ...several(ends.watches, "chat that goes on later", "chats that go on later"),
    ...several(ends.devices, "connected device", "connected devices"),
  ];
  const others = waiting.length > 1 ? `${waiting.slice(0, -1).join(", ")} and ${waiting.at(-1)}` : waiting[0];
  return [
    others && `${ends.agents > 0 ? `Also ${others}` : others} ${waiting.length === 1 && waiting[0]!.startsWith("1 ") ? "needs" : "need"} the server on this computer.`,
    "It can go on without the window. Open Vanish again to see what happened.",
  ]
    .filter(Boolean)
    .join(" ");
}

export function QuitDialog() {
  const cancel = () => {
    asking.set(null);
    Application.cancelQuitRequest();
  };
  return (
    <Dialog
      open={asking() !== null}
      size="lg"
      title={asking() ? heading(asking()!) : ""}
      description={asking() ? explanation(asking()!) : ""}
      onOpenChange={(open) => {
        if (!open) cancel();
      }}
      footer={
        <>
          <Button variant="outline" label="Cancel" onPress={cancel} />
          <Button variant="destructive-outline" label="Stop and quit" onPress={() => void finish("stop")} />
          <Button label="Keep running and quit" onPress={() => void finish("keep")} />
        </>
      }
    />
  );
}
