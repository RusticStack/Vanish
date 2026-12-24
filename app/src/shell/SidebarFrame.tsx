// The sidebar's frame: brand and navigation on top, the feature's list or the settings
// pages between, the utility pages at the bottom.
import { View } from "nsh";
import { titleBar } from "nsh/desktop";
import { SettingsNav } from "../features/settings/Nav";
import { AgentNewsNotice, lastUndo, MachineWarningButton, Sidebar, UndoNotice } from "../features/sidebar";
import { Button } from "../ui";
import { Brand } from "./brand/Brand";
import { runCommand } from "./commands";
import { shortcutFor } from "./keys/engine";
import { canGoBack, canGoForward, goBack, goForward, leaveUtility, navigate, route } from "./navigation";
import { setting } from "./settings";
import { Slot } from "./Slot";
import { UpdateNotice } from "./UpdateNotice";

/** Toggle and brand: at the sidebar's top, or in the main bar while it is closed. */
export function BrandCorner() {
  return (
    <View class="flex-row items-center gap-2">
      <Button
        variant="ghost"
        size="icon-sm"
        icon="panel-left"
        accessibilityLabel="Toggle main sidebar"
        hint="Toggle sidebar"
        keys={shortcutFor("sidebar.toggle")}
        onPress={() => runCommand("sidebar.toggle")}
      />
      <Brand word height={16} />
    </View>
  );
}

function Footer() {
  const utility = () => ["settings", "workflows", "usage"].includes(route().name);
  return (
    <View class="min-h-12 flex-row items-center gap-1 px-2">
      <If
        when={utility()}
        else={
          <View class="flex-row items-center gap-1">
            <Button variant="ghost" size="icon-sm" icon="settings" accessibilityLabel="Settings" hint="Settings" keys={shortcutFor("settings.open")} onPress={() => runCommand("settings.open")} />
            <If when={setting("usageInSidebar")}>
              <Button variant="ghost" size="icon-sm" icon="chart-no-axes-column" accessibilityLabel="Usage" hint="Usage" keys={shortcutFor("usage.open")} onPress={() => navigate({ name: "usage" })} />
            </If>
          </View>
        }
      >
        <Button variant="ghost" size="sm" icon="arrow-left" label="Back" onPress={leaveUtility} />
      </If>
      <View class="min-w-0 flex-1 flex-row"><UndoNotice /></View>
      {/* The way back is offered for seconds, and both do not fit. */}
      <If when={!lastUndo()}><UpdateNotice /></If>
      <MachineWarningButton />
    </View>
  );
}

export function SidebarFrame() {
  return (
    <View class="h-full min-w-0 flex-1 overflow-hidden border-r border-sidebar-border bg-sidebar text-sidebar-foreground" accessibilityLabel="Sidebar" role="navigation">
      <View class="flex-row items-center justify-between pl-2 pr-1" desktop={{ windowDrag: true }} style={{ height: titleBar().height || 40 }}>
        <BrandCorner />
        <View class="flex-row items-center">
          <Button variant="ghost" size="icon-xs" icon="arrow-left" accessibilityLabel="Go back" hint="Go back" keys={shortcutFor("navigation.back")} disabled={!canGoBack()} onPress={goBack} />
          <Button variant="ghost" size="icon-xs" icon="arrow-right" accessibilityLabel="Go forward" hint="Go forward" keys={shortcutFor("navigation.forward")} disabled={!canGoForward()} onPress={goForward} />
        </View>
      </View>
      <If
        when={route().name === "settings"}
        else={
          <Slot name="Sidebar">
            <Sidebar />
          </Slot>
        }
      >
        <SettingsNav />
      </If>
      <AgentNewsNotice />
      <Footer />
    </View>
  );
}
