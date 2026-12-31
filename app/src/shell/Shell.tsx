// The window: sidebar, main area, right panel, and what floats over them.
import { effect, reduceMotion, signal, untracked, View, windowSize, UrlScheme } from "nsh";
import { Application } from "nsh/desktop";
import { TurnOpening } from "../features/diff";
import { FilesOverlays } from "../features/files";
import { useWorkflowSaves } from "../features/workflows/edits";
import { SshPrompts } from "../features/settings/connections/ssh-prompts";
import { FileNotices } from "../features/settings/file-notices";
import { FirstRun } from "../features/settings/first-run/first-run";
import { Split, SplitPanel, Toaster } from "../ui";
import { Intro, QuickIntro } from "./brand/Intro";
import { MAIN_BESIDE_PANEL, PanelSheet, usePanelPlace } from "./chat-pane";
import { client } from "./client";
import { DialogHost } from "./dialogs";
import { GitHost } from "./git";
import { useShortcuts } from "./keys/engine";
import { awaitsUse, used } from "./in-use";
import { heldKeys, useHeldKeys } from "./keys/held";
import { useKeybindingProblems } from "./keys/problems";
import { useLaunchFolder } from "./launch-folder";
import { MainColumn } from "./MainColumn";
import { focusMain, useNotifications } from "./notify";
import { closePalette, Palette } from "./Palette";
import { openVanishLink } from "./prompt-links";
import { PanelsOf } from "./panels";
import { popOut, usePopouts } from "./popout";
import { ThreadsHost } from "./projects";
import { QuitDialog, useQuit } from "./quit";
import { RightPanel } from "./RightPanel";
import { useSession } from "./session";
import { loadSettings, setSetting, setting, settingsLoaded } from "./settings";
import { useShellCommands } from "./shell-commands";
import { SidebarFrame } from "./SidebarFrame";
import { SIDEBAR_MIN, sidebarEdge, sidebarLeast, sidebarResized, sidebarWidth } from "./sidebar-width";
import { useSnapShots } from "./snapshots";
import { useAppearance } from "./appearance";
import { useUpdates } from "./updates";
import { useWindowTitle } from "./window-title";
import { useZoom, zoomOnWheel } from "./zoom";

const MAIN_MIN = 640;

function useLinks() {
  UrlScheme.on("open", ({ url }) => {
    closePalette();
    if (!openVanishLink(url)) return console.warn("ignored a link that is not one of Vanish's shapes");
    focusMain();
  });
  Application.on("reopen", () => focusMain());
}

function StartAnimation() {
  const show = signal<"first" | "still" | "quick" | null>(null);
  const done = () => show.set(null);
  const ready = () => !awaitsUse() || client().threads.keys().length > 0 || client().projects().length > 0;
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
      } else if (!still && !ready()) show.set("quick");
    });
  });
  effect(() => {
    if (show() === "quick" && ready()) done();
  });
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

export function Panes() {
  const place = usePanelPlace(() => (setting("sidebarOpen") ? sidebarWidth() : 0));
  return (
    <>
      <Split onEdge={(index, state) => index === 0 && setting("sidebarOpen") && sidebarEdge(state)}>
        <SplitPanel
          size={sidebarWidth()}
          minSize={sidebarLeast()}
          maxSize={Math.max(SIDEBAR_MIN, windowSize().width - MAIN_MIN)}
          fixed
          visible={setting("sidebarOpen")}
          onResize={(event) => sidebarResized(event.size)}
        >
          <SidebarFrame />
        </SplitPanel>
        <SplitPanel minSize={MAIN_BESIDE_PANEL} visible={!place.maximized()}>
          <MainColumn rightmost={!place.beside()} />
        </SplitPanel>
        <SplitPanel
          size={place.size()}
          minSize={place.least}
          maxSize={place.most()}
          fixed={!place.maximized()}
          visible={place.beside()}
          onResize={(event) => place.resized(event.size)}
        >
          <If when={place.beside()}>
            <RightPanel />
          </If>
        </SplitPanel>
      </Split>
      <PanelSheet open={place.over()} />
    </>
  );
}

export function Shell() {
  void loadSettings();
  useShellCommands();
  useShortcuts();
  useKeybindingProblems();
  useHeldKeys();
  useZoom();
  useAppearance();
  useNotifications();
  useLinks();
  useLaunchFolder();
  useSession();
  useWorkflowSaves();
  useWindowTitle();
  usePopouts();
  useSnapShots();
  useQuit();
  useUpdates(popOut);

  return (
    <View
      class="flex-1 bg-background text-foreground"
      onKeyDown={(event) => (used(), heldKeys.onKeyDown(event))}
      onKeyUp={heldKeys.onKeyUp}
      onPressDown={awaitsUse() ? used : undefined}
      onMouseMove={awaitsUse() ? used : undefined}
      onWheel={(event) => (used(), zoomOnWheel(event))}
    >
      <PanelsOf value="main">
        <Panes />
        <TurnOpening />
      </PanelsOf>
      <Palette />
      <GitHost />
      <ThreadsHost />
      <DialogHost />
      <QuitDialog />
      <FilesOverlays />
      <Toaster />
      <StartAnimation />
      <SshPrompts />
      <FileNotices />
    </View>
  );
}
