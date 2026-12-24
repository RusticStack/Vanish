// The window: sidebar, main area, right panel, and what floats over them.
import { computed, effect, reduceMotion, signal, untracked, View, windowSize, UrlScheme } from "nsh";
import { Application, focusedWindow, titleBar } from "nsh/desktop";
import { TurnOpening } from "../features/diff";
import { FilesOverlays } from "../features/files";
import { SshPrompts } from "../features/settings/connections/ssh-prompts";
import { FirstRun } from "../features/settings/first-run/first-run";
import { Sheet, Split, SplitPanel, Toaster } from "../ui";
import { Intro, QuickIntro } from "./brand/Intro";
import { client, findThread } from "./client";
import { DialogHost } from "./dialogs";
import { GitHost } from "./git";
import { useShortcuts } from "./keys/engine";
import { heldKeys, useHeldKeys } from "./keys/held";
import { parseLink } from "./links";
import { MainColumn } from "./MainColumn";
import { currentChat, navigate } from "./navigation";
import { focusMain, useNotifications } from "./notify";
import { closePalette, Palette } from "./Palette";
import { panel, setPanelOpen } from "./panels";
import { ThreadsHost } from "./projects";
import { QuitDialog, useQuit } from "./quit";
import { RightPanel } from "./RightPanel";
import { useSession } from "./session";
import { loadSettings, setSetting, setting, settingsLoaded } from "./settings";
import { useShellCommands } from "./shell-commands";
import { SidebarFrame } from "./SidebarFrame";
import { Slot } from "./Slot";
import { useAppearance } from "./appearance";
import { useZoom } from "./zoom";

// Below this width the right panel lies over the app instead of beside it.
const NARROW = 980;
const MAIN_MIN = 640;
const MAIN_BESIDE_PANEL = 360;
const MIN_PANEL = 360;
// The handles between the panes.
const HANDLES = 2;

function useLinks() {
  UrlScheme.on("open", ({ url }) => {
    const to = parseLink(url);
    if (!to) return console.warn("ignored a link that is not one of Vanish's shapes");
    closePalette();
    navigate(to);
    focusMain();
  });
  Application.on("secondInstance", () => focusMain());
  Application.on("reopen", () => focusMain());
}

/** A chat on screen in the focused window counts as read, also when its agent finishes there. */
function useReadMarks() {
  // The state of its agent and not `unread`: a chat the user marks unread stays so while it is open.
  const status = computed(() => {
    const chat = currentChat();
    return chat ? findThread(chat)?.status : undefined;
  });
  effect(() => {
    const chat = currentChat();
    status();
    if (chat && focusedWindow()) untracked(() => client().markRead(chat));
  });
}

function StartAnimation() {
  const show = signal<"first" | "still" | "quick" | null>(null);
  let decided = false;
  effect(() => {
    if (decided || !settingsLoaded()) return;
    decided = true;
    untracked(() => {
      const still = reduceMotion();
      if (!setting("introSeen")) {
        show.set(still ? "still" : "first");
        setSetting("introSeen", true);
        setSetting("firstRunPending", true);
      } else if (!still) show.set("quick");
    });
  });
  const done = () => show.set(null);
  return (
    <>
      <If when={show() === "first" || show() === "still"}>
        <Intro still={show() === "still"} onDone={done} />
      </If>
      <If when={show() === "quick"}>
        <QuickIntro onDone={done} />
      </If>
      <If when={setting("firstRunPending") && show() !== "first" && show() !== "still"}>
        <FirstRun />
      </If>
    </>
  );
}

export function Shell() {
  void loadSettings();
  useShellCommands();
  useShortcuts();
  useHeldKeys();
  useZoom();
  useAppearance();
  useNotifications();
  useLinks();
  useReadMarks();
  useSession();
  useQuit();

  const narrow = () => windowSize().width < NARROW;
  const beside = () => panel().open && !narrow();
  const maximized = () => beside() && panel().maximized;
  const sidebar = () => (setting("sidebarOpen") ? setting("sidebarWidth") : 0);
  // The panel gives way first, so that it never reaches past the window.
  const panelWidth = () => Math.max(MIN_PANEL, Math.min(setting("rightPanelWidth"), windowSize().width - sidebar() - MAIN_BESIDE_PANEL - HANDLES));
  return (
    <View class="flex-1 bg-background text-foreground" onKeyDown={heldKeys.onKeyDown} onKeyUp={heldKeys.onKeyUp}>
      <Split>
        <SplitPanel
          size={setting("sidebarWidth")}
          minSize={208}
          maxSize={Math.max(208, windowSize().width - MAIN_MIN)}
          fixed
          visible={setting("sidebarOpen")}
          onResize={(event) => setSetting("sidebarWidth", event.size)}
        >
          <SidebarFrame />
        </SplitPanel>
        <SplitPanel minSize={MAIN_BESIDE_PANEL} visible={!maximized()}>
          <MainColumn rightmost={!beside()} />
        </SplitPanel>
        <SplitPanel
          size={panelWidth()}
          minSize={MIN_PANEL}
          maxSize={maximized() ? null : Math.max(MIN_PANEL, windowSize().width - sidebar() - MAIN_BESIDE_PANEL - HANDLES)}
          fixed={!maximized()}
          visible={beside()}
          onResize={(event) => setSetting("rightPanelWidth", event.size)}
        >
          <If when={beside()}>
            <RightPanel />
          </If>
        </SplitPanel>
      </Split>
      <Sheet open={panel().open && narrow()} onOpenChange={setPanelOpen} title="Right panel" bare>
        <View class="min-h-0 flex-1 bg-background" style={{ paddingTop: titleBar().height }}>
          <Slot name="Right panel">
            <RightPanel sheet />
          </Slot>
        </View>
      </Sheet>
      <Palette />
      <GitHost />
      <ThreadsHost />
      <DialogHost />
      <QuitDialog />
      <FilesOverlays />
      <TurnOpening />
      <Toaster />
      <StartAnimation />
      <SshPrompts />
    </View>
  );
}
