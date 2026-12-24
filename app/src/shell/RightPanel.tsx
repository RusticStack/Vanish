// The right panel: one tab per open surface, and the list of what can be opened.
import { keymap, Text, untracked, View, type JSX, type ViewRef } from "nsh";
import { titleBar } from "nsh/desktop";
import { Chat } from "../features/chat";
import { Composer } from "../features/composer";
import { DevicePanel } from "../features/device";
import { DiffPanel } from "../features/diff";
import { FilesPanel } from "../features/files";
import { PreviewPanel } from "../features/preview";
import { SubagentsPanel } from "../features/subagents";
import { TerminalPanel } from "../features/terminal";
import { WorkflowRunPanel } from "../features/workflows";
import { Button, DocumentTabs, Kbd, ListRow, Menu, type MenuEntry } from "../ui";
import type { PanelProps } from "./api";
import { findThread } from "./client";
import { registerCommands, runCommand } from "./commands";
import { focusWithin, provideKeyContext } from "./keys/context";
import { shortcutFor } from "./keys/engine";
import { currentChat, route } from "./navigation";
import { activateSurface, closeSurface, openSurface, panel, surfaceKinds, type Surface, type SurfaceKind } from "./panels";
import { registerRegion } from "./regions";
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
  return (
    <View class="min-h-0 flex-1">
      <Chat chat={chat()} server={server()} projectId={projectId()} embedded />
      <Composer chat={chat()} server={server()} projectId={projectId()} />
    </View>
  );
}

const bodies: Record<SurfaceKind, (props: PanelProps) => JSX.Element> = {
  preview: PreviewPanel,
  terminal: TerminalPanel,
  files: FilesPanel,
  file: FilesPanel,
  diff: DiffPanel,
  device: DevicePanel,
  subagents: SubagentsPanel,
  thread: SideChat,
  "workflow-run": WorkflowRunPanel,
};

const offered = (Object.entries(surfaceKinds) as [SurfaceKind, (typeof surfaceKinds)[SurfaceKind]][]).filter(([, info]) => info.key !== null);

function SurfaceList() {
  // Each letter opens its surface while the list is on screen.
  for (const [kind, info] of offered) keymap.bind(info.key!, () => openSurface(kind), { when: "notEditing" });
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
              onPress={() => openSurface(entry()[0])}
            />
          )}
        </Each>
      </View>
    </View>
  );
}

export function RightPanel(props: { sheet?: boolean }) {
  const active = () => panel().surfaces.find((surface) => surface.id === panel().active) ?? null;
  const addItems = (): MenuEntry[] =>
    offered.map(([kind, info]) => ({ label: info.title, icon: info.icon, onSelect: () => openSurface(kind) }));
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
  registerRegion("panel", () => body?.focus());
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
          tabs={panel().surfaces.map((surface) => ({ id: surface.id, label: surface.title, icon: surfaceKinds[surface.kind].icon }))}
          active={panel().active}
          onActivate={activateSurface}
          onClose={closeSurface}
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

/** The body of the active surface, made anew for each surface. */
function Show(props: { surface: Surface | null }) {
  return (
    <If when={props.surface} else={<SurfaceList />}>
      <Each of={props.surface ? [props.surface] : []} key={(surface) => surface.id}>
        {(surface) => {
          const Body = bodies[surface().kind];
          return (
            <Slot name={surface().title}>
              <Body chat={currentChat()} surface={surface()} />
            </Slot>
          );
        }}
      </Each>
    </If>
  );
}
