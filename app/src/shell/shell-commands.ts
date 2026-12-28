// The commands of the shell itself. Features register theirs where they are mounted.
import { chatKey, client, findProject, findThread } from "./client";
import { registerCommands, type Command } from "./commands";
import { copyReference } from "./copy";
import { openPullRequest } from "./PullRequestBadge";
import { prompt } from "./dialogs";
import { chatInFront, popoutInFront } from "./front";
import { openGitHomes } from "./git";
import { provideKeyContext } from "./keys/context";
import { attempt } from "./live";
import { canGoBack, canGoForward, currentChat, goBack, goForward, navigate, route } from "./navigation";
import { canReopen, closeSurfaces, openSurface, panel, panelKey, reopenSurface, setPanelOpen, showSurfaceList, toggleMaximized, togglePanel, toggleTerminal, type SurfaceKind } from "./panels";
import { openPalette, togglePalette } from "./Palette";
import { bringBack, popOut } from "./popout";
import { focusNextRegion } from "./regions";
import { setSetting, setting } from "./settings";
import { resetZoom, zoomBy } from "./zoom";
import { startNewChat } from "./unsent";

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
  void startNewChat({ server, projectId: withProject ? project!.id : null });
}

/** Opens a surface, or closes the panel when it already shows it. */
function toggleSurface(kind: SurfaceKind) {
  const now = panel();
  const shown = now.open && now.surfaces.find((surface) => surface.id === now.active)?.kind === kind;
  if (shown) setPanelOpen(false);
  else openSurface(kind);
}

function gitProject() {
  const chat = chatInFront();
  if (chat) {
    const projectId = findThread(chat)?.projectId;
    return projectId ? { chat, server: chat.server, projectId } : null;
  }
  const at = route();
  return at.name === "draft" && at.projectId ? { chat: null, server: at.server, projectId: at.projectId } : null;
}

const pullRequestInFront = () => {
  const chat = chatInFront();
  return (chat && findThread(chat)?.pullRequest) || null;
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
    { id: "workspace.focusNext", title: "Focus next workspace area", keywords: ["pane", "region"], run: () => focusNextRegion(1) },
    { id: "workspace.focusPrevious", title: "Focus previous workspace area", keywords: ["pane", "region"], run: () => focusNextRegion(-1) },
    { id: "settings.open", title: "Open settings", icon: "settings", run: () => navigate({ name: "settings", page: "general" }) },
    { id: "usage.open", title: "Open usage", icon: "chart-no-axes-column", run: () => navigate({ name: "usage" }) },
    {
      id: "git.homes",
      title: "Git remotes and large files",
      icon: "cloud-cog",
      keywords: ["primary", "mirror", "LFS", "Gitea", "GitHub", "download", "rescue"],
      enabled: () => gitProject() !== null,
      run: () => {
        const at = gitProject();
        if (at) openGitHomes(at.chat, at.server, at.projectId);
      },
    },
    {
      id: "thread.openPullRequest",
      title: "Open pull request",
      icon: "git-pull-request",
      enabled: () => !!pullRequestInFront(),
      run: () => void openPullRequest(pullRequestInFront()!),
    },
    {
      id: "pullRequest.copyNumber",
      title: "Copy pull request number",
      icon: "copy",
      enabled: () => !!pullRequestInFront(),
      run: () => void copyReference(`#${pullRequestInFront()!.number}`, "Pull request number"),
    },
    { id: "workflows.open", title: "Open workflows", icon: "workflow", run: () => navigate({ name: "workflows" }) },
    { id: "zoom.in", title: "Zoom in", keywords: ["text size"], run: () => zoomBy(1) },
    { id: "zoom.out", title: "Zoom out", keywords: ["text size"], run: () => zoomBy(-1) },
    { id: "zoom.reset", title: "Reset zoom", keywords: ["text size"], run: resetZoom },
    {
      id: "thread.rename",
      title: "Rename thread",
      icon: "pencil",
      enabled: () => chatInFront() !== null,
      run: async () => {
        const chat = chatInFront()!;
        const title = await prompt({ title: "Rename thread", label: "Thread name", value: findThread(chat)?.title ?? "", confirmLabel: "Rename" });
        if (title) await attempt("Could not rename the thread", client().renameThread(chat, title));
      },
    },
    {
      id: "thread.popout",
      // In that window it is the way back.
      get title() {
        return popoutInFront() ? "Return to main window" : "Pop out into window";
      },
      icon: "app-window",
      enabled: () => popoutInFront() !== null || (inChat() && setting("threadPopoutWindowsEnabled")),
      run: () => {
        const chat = popoutInFront();
        if (chat) bringBack(chat);
        else popOut(currentChat()!);
      },
    },
    {
      id: "thread.copyReference",
      // What a thread is about is its pull request, once it has one.
      get title() {
        return pullRequestInFront() ? "Copy pull request link" : "Copy thread link";
      },
      icon: "copy",
      enabled: () => chatInFront() !== null,
      run: () => {
        const pullRequest = pullRequestInFront();
        void (pullRequest ? copyReference(pullRequest.url, "Pull request link") : copyReference(`vanish://thread/${chatKey(chatInFront()!)}`, "Thread link"));
      },
    },
  ];
  registerCommands(commands);
}
