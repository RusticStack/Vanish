// Quitting: whether the agents on this computer go on without the window.
import { signal, untracked } from "nsh";
import { Application, currentWindow, Window, windows } from "nsh/desktop";
import { Button, Dialog } from "../ui";
import { client } from "./client";
import { noteQuitReason } from "./session";
import { setting } from "./settings";

type Agents = "keep" | "stop";

const asking = signal<number | null>(null);
let finishing = false;

/** What to do without asking, or null when only the user can say. */
function decided(): Agents | null {
  return untracked(() => {
    const choice = setting("agentsOnQuit");
    if (choice !== "ask") return choice;
    return client().working() === 0 ? "stop" : null;
  });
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

function request() {
  const main = Window.get("main");
  const agents = decided();
  if (agents || !main) return void finish(agents ?? "keep");
  main.focus();
  asking.set(untracked(() => client().working()));
}

// Listened to outside every component, which may be gone by then. The app ends itself, because
// ending the server can take longer than the system waits for a listener of `quit`.
Application.setQuitMode("explicit");
Application.on("quitRequest", () => {
  noteQuitReason("quit asked for by the user or the system");
  request();
});
Application.on("lastWindowClosed", () => void finish(decided() ?? "keep"));

/** Call once in the main window: closing it asks first when agents would stop. */
export function useQuit() {
  const window = currentWindow();
  window.set({ closeOnPress: false });
  // Chats in windows of their own stay open, and the app with them.
  window.on("closePress", () => (windows().length > 1 ? window.close() : request()));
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
      title={asking() === 1 ? "An agent is still working" : `${asking() ?? 0} agents are still working`}
      description="They can go on without the window. Open Vanish again to see what they did."
      onOpenChange={(open) => {
        if (!open) cancel();
      }}
      footer={
        <>
          <Button variant="outline" label="Cancel" onPress={cancel} />
          <Button variant="destructive-outline" label="Stop them and quit" onPress={() => void finish("stop")} />
          <Button label="Let them work and quit" onPress={() => void finish("keep")} />
        </>
      }
    />
  );
}
