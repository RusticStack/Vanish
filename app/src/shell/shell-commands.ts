// The commands of the shell itself. Features register theirs where they are mounted.
import { appInfo, Clipboard } from "nsh";
import { chatKey, client, findProject, findThread } from "./client";
import { registerCommands, type Command } from "./commands";
import { openPullRequest } from "./PullRequestBadge";
import { confirm, prompt } from "./dialogs";
import { provideKeyContext } from "./keys/context";
import { attempt } from "./live";
import { canGoBack, canGoForward, currentChat, goBack, goForward, navigate, replace, route } from "./navigation";
import { canReopen, closeSurfaces, openSurface, panel, panelKey, reopenSurface, setPanelOpen, showSurfaceList, toggleMaximized, togglePanel, toggleTerminal, type SurfaceKind } from "./panels";
import { openPalette, togglePalette } from "./Palette";
import { popOut } from "./popout";
import { focusNextRegion } from "./regions";
import { setSetting, setting } from "./settings";
import { resetZoom, zoomBy } from "./zoom";

/** The project of what is on screen, else the first. */
function currentProject() {
  const at = route();
  const chat = currentChat();
  if (chat) return findProject(chat.server, findThread(chat)?.projectId ?? null);
  if (at.name === "draft") return findProject(at.server, at.projectId);
  return client().projects()[0];
}

function newThread(withProject: boolean) {
  const project = currentProject();
  if (withProject && !project) return openPalette("new-thread");
  const server = project?.server ?? client().connections()[0]?.server ?? "local";
  navigate({ name: "draft", server, projectId: withProject ? project!.id : null });
}

/** Opens a surface, or closes the panel when it already shows it. */
function toggleSurface(kind: SurfaceKind) {
  const now = panel();
  const shown = now.open && now.surfaces.find((surface) => surface.id === now.active)?.kind === kind;
  if (shown) setPanelOpen(false);
  else openSurface(kind);
}

const thread = () => {
  const chat = currentChat();
  return chat ? findThread(chat) : undefined;
};

export function useShellCommands() {
  provideKeyContext("rightPanelOpen", () => panel().open);
  provideKeyContext("terminalOpen", () => panel().terminal);
  provideKeyContext("usagePageOpen", () => route().name === "usage");

  const panels = () => panelKey() !== null;
  const inChat = () => currentChat() !== null;
  const commands: Command[] = [
    { id: "chat.newLocal", get title() { return `New thread in ${currentProject()?.title ?? "a project"}`; }, run: () => newThread(true) },
    { id: "chat.new", title: "New thread", icon: "square-pen", run: () => newThread(true) },
    { id: "chat.newWithoutProject", title: "New thread without a project", icon: "square-pen", run: () => newThread(false) },
    { id: "commandPalette.toggle", run: togglePalette },
    { id: "sidebar.toggle", title: "Toggle sidebar", icon: "panel-left", run: () => setSetting("sidebarOpen", !setting("sidebarOpen")) },
    { id: "navigation.back", title: "Go back", icon: "arrow-left", enabled: canGoBack, run: goBack },
    { id: "navigation.forward", title: "Go forward", icon: "arrow-right", enabled: canGoForward, run: goForward },
    { id: "rightPanel.toggle", title: "Toggle right panel", icon: "panel-right", enabled: panels, run: togglePanel },
    { id: "rightPanel.toggleMaximized", title: "Maximize or restore the right panel", icon: "maximize-2", enabled: panels, run: toggleMaximized },
    { id: "rightPanel.new", title: "Open a surface", icon: "plus", enabled: panels, run: showSurfaceList },
    {
      id: "rightPanel.close",
      enabled: () => panel().open,
      run: () => {
        const active = panel().active;
        if (active) closeSurfaces([active]);
        else setPanelOpen(false);
      },
    },
    { id: "view.reopenClosed", title: "Reopen closed surface", enabled: canReopen, run: reopenSurface },
    { id: "diff.toggle", title: "Toggle diff", icon: "file-diff", enabled: panels, run: () => toggleSurface("diff") },
    { id: "preview.toggle", title: "Toggle browser", icon: "globe", enabled: panels, run: () => toggleSurface("preview") },
    { id: "terminal.toggle", title: "Toggle terminal", icon: "panel-bottom", enabled: panels, run: toggleTerminal },
    { id: "threadPanel.toggle", title: "Toggle thread panel", icon: "panels-top-left", enabled: inChat, run: () => setSetting("threadPanelOpen", !setting("threadPanelOpen")) },
    { id: "workspace.focusNext", run: () => focusNextRegion(1) },
    { id: "workspace.focusPrevious", run: () => focusNextRegion(-1) },
    { id: "settings.open", title: "Open settings", icon: "settings", run: () => navigate({ name: "settings", page: "general" }) },
    { id: "usage.open", title: "Open usage", icon: "chart-no-axes-column", run: () => navigate({ name: "usage" }) },
    {
      id: "thread.openPullRequest",
      title: "Open pull request on GitHub",
      icon: "git-pull-request",
      enabled: () => Boolean(thread()?.pullRequest),
      run: () => void openPullRequest(thread()!.pullRequest!),
    },
    {
      id: "pullRequest.copyNumber",
      title: "Copy pull request number",
      icon: "copy",
      enabled: () => Boolean(thread()?.pullRequest),
      run: () => void Clipboard.writeText(`#${thread()!.pullRequest!.number}`),
    },
    { id: "workflows.open", title: "Open workflows", icon: "workflow", run: () => navigate({ name: "workflows" }) },
    { id: "zoom.in", title: "Zoom in", keywords: ["text size"], run: () => zoomBy(1) },
    { id: "zoom.out", title: "Zoom out", keywords: ["text size"], run: () => zoomBy(-1) },
    { id: "zoom.reset", title: "Reset zoom", keywords: ["text size"], run: resetZoom },
    {
      id: "thread.rename",
      title: "Rename thread",
      icon: "pencil",
      enabled: inChat,
      run: async () => {
        const chat = currentChat()!;
        const title = await prompt({ title: "Rename thread", label: "Thread name", value: thread()?.title ?? "", confirmLabel: "Rename" });
        if (title) await attempt("Could not rename the thread", client().renameThread(chat, title));
      },
    },
    {
      id: "thread.pin",
      get title() {
        return thread()?.pinned ? "Unpin thread" : "Pin thread";
      },
      icon: "pin",
      enabled: inChat,
      run: () => {
        const pinned = thread()?.pinned;
        void attempt(pinned ? "Could not unpin the thread" : "Could not pin the thread", client().setThreadPinned(currentChat()!, !pinned));
      },
    },
    {
      id: "thread.settle",
      get title() {
        return thread()?.settled ? "Reopen thread" : "Settle thread";
      },
      icon: "check",
      enabled: inChat,
      run: () => {
        const settled = thread()?.settled;
        void attempt(settled ? "Could not reopen the thread" : "Could not settle the thread", client().setThreadSettled(currentChat()!, !settled));
      },
    },
    {
      id: "thread.popout",
      title: "Pop out into window",
      icon: "app-window",
      enabled: () => inChat() && setting("threadPopoutWindowsEnabled"),
      run: () => popOut(currentChat()!),
    },
    {
      id: "thread.copyReference",
      title: "Copy thread link",
      icon: "copy",
      enabled: inChat,
      run: () => void Clipboard.writeText(`vanish://thread/${chatKey(currentChat()!)}`),
    },
    {
      id: "thread.delete",
      title: "Delete thread",
      icon: "trash-2",
      enabled: inChat,
      run: async () => {
        const chat = currentChat()!;
        const ok = await confirm({
          title: `Delete “${thread()?.title ?? "this thread"}”?`,
          description: "The thread and its history are removed. This cannot be undone.",
          confirmLabel: "Delete",
          destructive: true,
        });
        if (!ok) return;
        if (await attempt("Could not delete the thread", client().deleteThread(chat))) replace({ name: "home" });
      },
    },
    { id: "gallery.open", title: "Open control gallery", icon: "panels-top-left", enabled: () => appInfo().development, run: () => navigate({ name: "gallery" }) },
  ];
  registerCommands(commands);
}
