// The right panel: one tab per open surface, and the list of what can be opened.
import { Clipboard, computed, keymap, Text, untracked, View, type JSX, type ViewRef } from "nsh";
import { titleBar } from "nsh/desktop";
import { Chat } from "../features/chat";
import { DevicePanel } from "../features/device";
import { DiffPanel } from "../features/diff";
import { AttachmentPanel, FilesPanel } from "../features/files";
import { PreviewPanel } from "../features/preview";
import { SubagentsPanel } from "../features/subagents";
import { TerminalPanel } from "../features/terminal";
import { WorkflowRunPanel } from "../features/workflows";
import { Button, DocumentTabs, fileIcon, Kbd, ListRow, Menu, toast, type MenuEntry } from "../ui";
import type { PanelProps } from "./api";
import { findThread } from "./client";
import { followSide, SideThreadHeader } from "./family";
import { command, registerCommands, runCommand } from "./commands";
import { focusWithin, provideKeyContext } from "./keys/context";
import { shortcutFor } from "./keys/engine";
import { fullPath, openNewDiff } from "./files";
import { currentChat, route } from "./navigation";
import { activateSurface, closeSurfaces, isUnsaved, keepSurface, moveSurface, openSurface, panel, surfaceKinds, type Surface, type SurfaceKind } from "./panels";
import { registerRegion } from "./regions";
import { Reply } from "./Reply";
import { Slot } from "./Slot";

function SideChat(props: PanelProps) {
  const chat = () => props.surface.chat ?? null;
  const server = () => chat()?.server ?? props.chat?.server ?? "local";
  const projectId = () => {
    const shown = chat() ?? props.chat;
    const at = route();
    if (shown) return findThread(shown)?.projectId ?? null;
    return at.name === "draft" ? at.projectId : null;
  };
  const side = followSide(chat);
  const inside = focusWithin();
  return (
    <View class="min-h-0 flex-1" {...inside.handlers}>
      <If when={chat()}>{(shown) => <SideThreadHeader chat={shown()} surface={props.surface.id} side={side} />}</If>
      <Chat chat={chat()} server={server()} projectId={projectId()} embedded focused={inside.focused()} />
      <Reply chat={chat()} server={server()} projectId={projectId()} embedded />
    </View>
  );
}

const bodies: Record<SurfaceKind, (props: PanelProps) => JSX.Element> = {
  preview: PreviewPanel,
  terminal: TerminalPanel,
  files: FilesPanel,
  file: FilesPanel,
  attachment: AttachmentPanel,
  diff: DiffPanel,
  device: DevicePanel,
  subagents: SubagentsPanel,
  thread: SideChat,
  "workflow-run": WorkflowRunPanel,
};

const offered = (Object.entries(surfaceKinds) as [SurfaceKind, (typeof surfaceKinds)[SurfaceKind]][]).filter(([, info]) => info.key !== null);

const sideChats = () => !!command("composer.sideChat");
/** A side chat is started by the composer of the chat on screen, a diff starts as new ones do; everything else just opens. */
function openKind(kind: SurfaceKind) {
  if (kind === "thread") runCommand("composer.sideChat");
  else if (kind === "diff") openNewDiff(untracked(currentChat));
  else openSurface(kind);
}

function SurfaceList() {
  // Each letter opens its surface while the list is on screen.
  for (const [kind, info] of offered) keymap.bind(info.key!, () => openKind(kind), { when: "notEditing" });
  // It takes the keyboard from the message field, where a letter would be text.
  let list: ViewRef | undefined;
  queueMicrotask(() => list?.focus());
  return (
    <View class="flex-1 items-center justify-center p-4" focusable ref={(view: ViewRef) => void (list = view)}>
      <View class="w-80 gap-1">
        <Text class="pb-2 text-center text-sm font-medium text-foreground" role="header">
          Open a surface
        </Text>
        <Each of={offered} key={([kind]) => kind}>
          {(entry) => (
            <ListRow
              title={entry()[1].title}
              icon={entry()[1].icon}
              trailing={<Kbd label={entry()[1].key!.toUpperCase()} />}
              subtitle={entry()[0] === "thread" && !sideChats() ? "Available after the first message." : undefined}
              onPress={() => openKind(entry()[0])}
            />
          )}
        </Each>
      </View>
    </View>
  );
}

function iconOf({ kind, resource, title }: Surface) {
  if (kind === "file") return fileIcon(resource ?? title);
  return kind === "attachment" ? fileIcon(title) : surfaceKinds[kind].icon;
}

function tabMenu(id: string): MenuEntry[] {
  const all = panel().surfaces;
  const at = all.findIndex((surface) => surface.id === id);
  const surface = all[at];
  if (!surface) return [];
  const copyPath = async () => {
    const path = await fullPath(currentChat(), surface.resource!);
    if ((await Clipboard.writeText(path)) === "failed") toast({ type: "error", title: "Failed to copy path" });
  };
  return [
    surface.preview && { label: "Keep open", onSelect: () => keepSurface(id) },
    surface.kind === "file" && { label: "Copy path", onSelect: () => void copyPath() },
    { label: "Close", onSelect: () => closeSurfaces([id]) },
    { label: "Close others", disabled: all.length < 2, onSelect: () => closeSurfaces(all.filter((item) => item.id !== id).map((item) => item.id)) },
    { label: "Close to the right", disabled: at === all.length - 1, onSelect: () => closeSurfaces(all.slice(at + 1).map((item) => item.id)) },
    { label: "Close all", onSelect: () => closeSurfaces(all.map((item) => item.id)) },
  ];
}

export function RightPanel(props: { sheet?: boolean }) {
  const active = computed(() => panel().surfaces.find((surface) => surface.id === panel().active) ?? null);
  const addItems = (): MenuEntry[] =>
    offered.map(([kind, info]) => ({ label: info.title, icon: info.icon, disabled: kind === "thread" && !sideChats(), onSelect: () => openKind(kind) }));
  // Shortcuts go to the panel once it was pressed, as in the original: find, zoom of a page.
  const area = focusWithin();
  let body: ViewRef | undefined;
  provideKeyContext("previewFocus", () => area.focused() && active() !== null && active()!.kind !== "thread");
  const notBrowser = () => active()?.kind !== "preview";
  registerCommands([
    { id: "preview.zoomIn", enabled: notBrowser, run: () => runCommand("zoom.in") },
    { id: "preview.zoomOut", enabled: notBrowser, run: () => runCommand("zoom.out") },
    { id: "preview.resetZoom", enabled: notBrowser, run: () => runCommand("zoom.reset") },
  ]);
  registerRegion("panel", () => body?.focus(), area.focused);
  const pressed = () => {
    requestAnimationFrame(() => {
      if (!untracked(area.focused)) body?.focus();
    });
  };
  return (
    <View class="h-full min-w-0 flex-1 bg-background" role="region" accessibilityLabel="Right panel">
      <View
        class="flex-row items-center gap-1 border-b border-border pl-2"
        desktop={{ windowDrag: true }}
        style={{ height: titleBar().height || 40, paddingRight: props.sheet ? 8 : titleBar().right + 8 }}
      >
        <DocumentTabs
          accessibilityLabel="Open surfaces"
          tabs={panel().surfaces.map((surface) => ({
            id: surface.id,
            label: surface.title,
            icon: iconOf(surface),
            preview: surface.preview,
            unsaved: isUnsaved(surface.id),
          }))}
          active={panel().active}
          onActivate={activateSurface}
          onClose={(id) => closeSurfaces([id])}
          onKeep={keepSurface}
          onMove={moveSurface}
          menu={tabMenu}
        />
        <Menu trigger={<Button variant="ghost" size="icon-xs" icon="plus" accessibilityLabel="Add surface" />} items={addItems()} />
        <View class="flex-1" />
        <Button
          variant="ghost"
          size="icon-sm"
          icon={panel().maximized ? "minimize-2" : "maximize-2"}
          accessibilityLabel={panel().maximized ? "Restore panel size" : "Maximize panel"}
          hint={panel().maximized ? "Restore panel size" : "Maximize panel"}
          keys={shortcutFor("rightPanel.toggleMaximized")}
          selected={panel().maximized}
          onPress={() => runCommand("rightPanel.toggleMaximized")}
        />
        <Button variant="ghost" size="icon-sm" icon="panel-bottom" accessibilityLabel="Toggle terminal" hint="Toggle terminal" keys={shortcutFor("terminal.toggle")} selected={panel().terminal} onPress={() => runCommand("terminal.toggle")} />
        <Button variant="ghost" size="icon-sm" icon="panel-right" accessibilityLabel="Close right panel" hint="Toggle right panel" keys={shortcutFor("rightPanel.toggle")} selected onPress={() => runCommand("rightPanel.toggle")} />
      </View>
      <View
        ref={(view) => (body = view)}
        class="min-h-0 flex-1 focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring"
        role="region"
        accessibilityLabel={active()?.title ?? "Surfaces"}
        focusable
        onTouchStart={pressed}
        {...area.handlers}
      >
        <Show surface={active()} />
      </View>
    </View>
  );
}

/** What a surface shows. */
export function SurfaceBody(props: { surface: Surface }) {
  const Body = bodies[untracked(() => props.surface.kind)];
  return (
    <Slot name={props.surface.title}>
      <Body chat={currentChat()} surface={props.surface} />
    </Slot>
  );
}

/** The body of the active surface, made anew for each surface; all files share one. */
function Show(props: { surface: Surface | null }) {
  return (
    <If when={props.surface} else={<SurfaceList />}>
      <Each of={props.surface ? [props.surface] : []} key={(surface) => (surface.kind === "file" ? "files" : surface.id)}>
        {(surface) => <SurfaceBody surface={surface()} />}
      </Each>
    </If>
  );
}
