// Quitting: whether the server of this computer, and those in its WSL distributions, go on without
// the window.
import { signal, Text, untracked, View } from "nsh";
import { Application, currentWindow, Window, windows } from "nsh/desktop";
import type { QuitEffects } from "vanish-native";
import { saveDocuments, unsavedFiles } from "../features/files/documents";
import { Button, Dialog, dismissToast, toast } from "../ui";
import { client, localKey } from "./client";
import { flushDrafts } from "./drafts";
import { noteQuitReason } from "./session";
import { setting } from "./settings";

/** The servers that quitting can end, while the user is asked. */
const asking = signal<readonly QuitEffects[] | null>(null);
const blocked = signal<{ ending: readonly QuitEffects[]; files: string[]; stored: boolean } | null>(null);
let finishing = false;

/** Without a connection to it the server of this computer cannot be asked, and what the list shows last counts. */
async function effects(): Promise<readonly QuitEffects[]> {
  const all = await client().quitEffects();
  const known = all.some((ends) => !ends.distribution);
  const seen = { server: localKey(), unknown: false, service: false, schedules: 0, workflows: 0, watches: 0, devices: 0 };
  const servers = known ? all : [{ ...seen, agents: untracked(() => client().working()) }, ...all];
  // The system started a service, not the app.
  return servers.filter((ends) => !ends.service);
}

const isBusy = (ends: QuitEffects) => ends.unknown || ends.agents + ends.schedules + ends.workflows + ends.watches + ends.devices > 0;
const idle = (servers: readonly QuitEffects[]) => servers.filter((ends) => !isBusy(ends));

/** Which servers to end without asking, or null when only the user can say. */
function decided(servers: readonly QuitEffects[]): readonly QuitEffects[] | null {
  const choice = untracked(() => setting("agentsOnQuit"));
  if (choice === "keep") return [];
  return choice === "stop" || !servers.some(isBusy) ? servers : null;
}

async function finish(ending: readonly QuitEffects[], keepCopies = false) {
  if (finishing) return;
  finishing = true;
  asking.set(null);
  blocked.set(null);
  if (!keepCopies) await saveDocuments();
  const stored = await flushDrafts();
  const files = unsavedFiles();
  const main = Window.get("main");
  if (!stored || (main && files.length && !keepCopies)) {
    finishing = false;
    if (main) {
      blocked.set({ ending, files, stored });
      main.focus();
    } else {
      // The last window was a detached chat or browser. There is no dialog host left.
      Application.cancelQuitRequest();
      const retry = Window.get("retry-save") ?? Window.open(() => <RetrySave ending={ending} />, {
        id: "retry-save", title: "Vanish", defaultSize: { width: 440, height: 210 },
      });
      retry.focus();
    }
    return;
  }
  try {
    if (ending.length > 0) {
      // A server saves for a moment; no window waits for that.
      for (const window of windows()) window.hide();
      await Promise.allSettled(ending.map(({ server }) => client().endServer(server)));
    }
  } finally {
    Application.quit();
  }
}

async function request() {
  if (finishing) return;
  const main = Window.get("main");
  if (main && untracked(blocked)) return main.focus();
  const servers = await effects();
  const ending = decided(servers);
  if (ending || !main) return void finish(ending ?? idle(servers));
  main.focus();
  asking.set(servers);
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
Application.on("lastWindowClosed", () => void effects().then((servers) => finish(decided(servers) ?? idle(servers))));

/** Call once in the main window: closing it asks first when something would stop. */
export function useQuit() {
  const window = currentWindow();
  window.set({ closeOnPress: false });
  // Chats in windows of their own stay open, and the app with them.
  window.on("closePress", () => (windows().length > 1 ? window.close() : void request()));
}

const several = (count: number, one: string, more: string) => (count === 0 ? [] : [count === 1 ? `1 ${one}` : `${count} ${more}`]);

function heading(servers: readonly QuitEffects[]) {
  const agents = servers.reduce((sum, ends) => sum + ends.agents, 0);
  if (agents > 0) return agents === 1 ? "An agent is still working" : `${agents} agents are still working`;
  return servers.some((ends) => ends.unknown) ? "Something may still be running" : "Vanish still has something to do";
}

/** What needs one server. The heading has counted the agents; `named` says also how many are its own. */
function needs(ends: QuitEffects, named: boolean) {
  const place = ends.distribution ? `in ${ends.distribution}` : "on this computer";
  if (ends.unknown) return `The server ${place} did not say what it is doing.`;
  const parts = [
    ...(named ? several(ends.agents, "agent", "agents") : []),
    ...several(ends.schedules, "scheduled task", "scheduled tasks"),
    ...several(ends.workflows, "workflow run", "workflow runs"),
    ...several(ends.watches, "chat that goes on later", "chats that go on later"),
    ...several(ends.devices, "connected device", "connected devices"),
  ];
  if (parts.length === 0) return "";
  const list = parts.length > 1 ? `${parts.slice(0, -1).join(", ")} and ${parts.at(-1)}` : parts[0]!;
  return `${!named && ends.agents > 0 ? "Also " : ""}${list} ${parts.length === 1 && list.startsWith("1 ") ? "needs" : "need"} the server ${place}.`;
}

function explanation(servers: readonly QuitEffects[]) {
  const busy = servers.filter(isBusy);
  const named = busy.some((ends) => ends.distribution);
  return [
    ...busy.map((ends) => needs(ends, named)),
    `${busy.length > 1 ? "They" : "It"} can go on without the window.`,
    busy.some((ends) => !ends.unknown) && "Open Vanish again to see what happened.",
  ]
    .filter(Boolean)
    .join(" ");
}

export function QuitDialog() {
  const cancel = () => {
    asking.set(null);
    blocked.set(null);
    Application.cancelQuitRequest();
  };
  return (
    <>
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
            <Button variant="destructive-outline" label="Stop and quit" onPress={() => void finish(asking() ?? [])} />
            <Button label="Keep running and quit" onPress={() => void finish(idle(asking() ?? []))} />
          </>
        }
      />
      <If when={blocked()}>
        {(work) => (
          <Dialog
            open
            size="lg"
            title={work().stored ? "Some files are not saved" : "Could not keep your edits"}
            description={work().stored
              ? "Vanish kept a copy on this device. Open each file again to recover your edits. The copy on the server may be different."
              : "Some changes are only in memory. Keep Vanish open until you can save them on this device."}
            onOpenChange={cancel}
            footer={
              <>
                <Button variant="outline" label="Keep editing" onPress={cancel} />
                <Button variant="outline" label="Try again" onPress={() => void finish(work().ending)} />
                <If when={work().stored}>
                  <Button label="Keep copies and quit" onPress={() => void finish(work().ending, true)} />
                </If>
              </>
            }
          >
            <Each of={work().files.slice(0, 4)} key={(_, index) => index}>
              {(path) => <Text class="truncate font-mono text-xs text-foreground">{path()}</Text>}
            </Each>
            <If when={work().files.length > 4}>
              <Text class="text-xs text-muted-foreground">And {work().files.length - 4} more</Text>
            </If>
          </Dialog>
        )}
      </If>
    </>
  );
}

function RetrySave(props: { ending: readonly QuitEffects[] }) {
  currentWindow().set({ closeOnPress: false });
  return (
    <View class="flex-1 justify-center gap-4 bg-background p-6">
      <Text class="text-sm text-foreground">Some edits are only in memory. Keep Vanish open until you can save them on this device.</Text>
      <Button label="Try again" onPress={() => void finish(props.ending)} />
    </View>
  );
}
