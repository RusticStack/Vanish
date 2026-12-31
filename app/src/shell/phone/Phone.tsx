// The phone: one stack of pages, the lists at its bottom, and what floats over them.
import { computed, effect, lifecycle, signal, untracked, UrlScheme, View } from "nsh";
import { createNavStack, NavStack } from "nsh/base";
import { SendLater } from "../../features/composer/send-later";
import { FilesOverlays } from "../../features/files";
import { useWorkflowSaves } from "../../features/workflows/edits";
import { hasComputers } from "../../features/phone/computers";
import { useLauncher } from "../../features/phone/launcher";
import { useNotices } from "../../features/phone/notices";
import { inSample } from "../../features/phone/sample";
import { useShared } from "../../features/phone/shared";
import { Welcome } from "../../features/phone/welcome";
import { newThread } from "../../features/sidebar/actions";
import { onePage, Toaster, useForm } from "../../ui";
import { useAppearance } from "../appearance";
import { useLongAway } from "../away";
import { chatKey, client, findThread } from "../client";
import { DialogHost } from "../dialogs";
import { GitHost } from "../git";
import { useShortcuts } from "../keys/engine";
import { openVanishLink } from "../prompt-links";
import { currentChat, goBack, navigate, openFresh, pages, type Route } from "../navigation";
import { useNotifications } from "../notify";
import { closePalette, Palette } from "../Palette";
import { closePanel } from "../panels";
import { ThreadsHost } from "../projects";
import { useSession } from "../session";
import { loadSettings, settingsLoaded } from "../settings";
import { useShellCommands } from "../shell-commands";
import { useUpdates } from "../updates";
import { useZoom } from "../zoom";
import { ChatPage, DraftPage } from "./Chat";
import { Home, homeTab } from "./Home";
import { SettingsPageView } from "./settings";
import { SurfaceView } from "./Surface";
import { leaveSurface, surfacePages, useSurfaces, type SurfacePage } from "./surfaces";
import { Wide } from "./Wide";

type PhonePage = Route | SurfacePage;

/** Links and pressed notifications open right on the list: back leads there. */
function useLinks() {
  UrlScheme.on("open", ({ url }) => {
    closePalette();
    if (/^vanish:\/\/new\/?$/.test(url)) {
      openFresh({ name: "home" });
      newThread();
    } else if (!openVanishLink(url, openFresh)) console.warn("ignored a link that is not one of Vanish's shapes");
  });
}

/** A chat on screen counts as read, also when its agent finishes there. */
function useReadMarks() {
  const status = computed(() => {
    const chat = currentChat();
    return chat ? findThread(chat)?.status : undefined;
  });
  effect(() => {
    const chat = currentChat();
    status();
    if (chat && lifecycle() === "active") untracked(() => client().markRead(chat));
  });
}

/** A chat that left the stack opens as itself the next time, without what lay on it. */
function useClosedChats() {
  let before = new Set<string>();
  effect(() => {
    const now = new Set(pages().flatMap((page) => (page.name === "chat" ? [chatKey(page.chat)] : [])));
    for (const key of before) if (!now.has(key)) untracked(() => closePanel(key));
    before = now;
  });
}

function show(page: PhonePage) {
  switch (page.name) {
    case "home":
    case "workflows":
    case "usage":
      return <Home />;
    case "chat":
      return <ChatPage chat={page.chat} />;
    case "draft":
      return <DraftPage route={page} />;
    case "settings":
      return <SettingsPageView page={page.page} />;
    case "surface":
      return <SurfaceView page={page} />;
  }
}

function Pages() {
  useSurfaces();
  useClosedChats();
  // Two of them are tabs: asking for one shows the first page with it.
  effect(() => {
    const { name } = pages().at(-1)!;
    if (name !== "usage" && name !== "workflows") return;
    untracked(() => {
      homeTab.set(name);
      navigate({ name: "home" });
    });
  });
  const wanted = computed((): readonly PhonePage[] => [...pages(), ...surfacePages()]);
  const stack = createNavStack<PhonePage>([...untracked(wanted)]);
  effect(() => {
    const next = wanted();
    untracked(() => {
      const now = stack.routes();
      if (now.length !== next.length || now.some((page, at) => page !== next[at])) stack.setRoutes([...next]);
    });
  });
  // Only the system's back takes pages away without being asked to.
  const follow = (left: readonly PhonePage[]) => {
    const gone = untracked(wanted).length - left.length;
    for (let i = 0; i < gone; i++) {
      if (untracked(surfacePages).length > 0) leaveSurface();
      else goBack();
    }
  };
  return (
    <NavStack state={stack} class="flex-1" onChange={(event) => follow(event.routes)}>
      {(page) => show(page)}
    </NavStack>
  );
}

export function Phone() {
  useForm();
  void loadSettings();
  useShellCommands();
  useShortcuts();
  useZoom();
  useAppearance();
  useReadMarks();
  useWorkflowSaves();
  const welcome = signal(!inSample && !untracked(hasComputers));
  if (!inSample) {
    useNotifications();
    useLinks();
    useSession();
    useLongAway();
    useNotices();
    useLauncher();
    // A phone has no windows of single chats.
    useUpdates(() => {});
    useShared(() => pages().at(-1)!, () => {
      homeTab.set("chats");
      openFresh({ name: "home" });
    });
    // The first steps stay until their last one is answered.
    effect(() => {
      if (!hasComputers()) welcome.set(true);
    });
  }
  return (
    <View class="flex-1 bg-background text-foreground">
      <If when={settingsLoaded()}>
        <If when={!welcome()} else={<Welcome onDone={() => welcome.set(false)} />}>
          <If when={onePage()} else={<Wide />}><Pages /></If>
          <SendLater />
        </If>
      </If>
      <Palette />
      <GitHost />
      <ThreadsHost />
      <DialogHost />
      <FilesOverlays />
      <Toaster />
    </View>
  );
}
