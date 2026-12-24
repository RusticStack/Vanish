// The first page of the phone: the chats, the usage and the settings, one tab each.
import { BackHandler } from "nsh/mobile";
import { cleanup, computed, effect, signal, untracked, View } from "nsh";
import { NavPage } from "nsh/base";
import { ThreadList } from "../../features/sidebar";
import { newThread } from "../../features/sidebar/actions";
import { ScopeMenu } from "../../features/sidebar/header";
import { query, searchFocus, setQuery } from "../../features/sidebar/search";
import { clearSelection, SelectionActions, selectionSize } from "../../features/phone/selection";
import { SharedBar } from "../../features/phone/shared";
import { MetricTabs, UsageBar, UsagePage } from "../../features/usage";
import { WorkflowsBar, WorkflowsPage } from "../../features/workflows";
import { place } from "../../features/workflows/state";
import { Button, FloatingButton, SearchInput, TabBar, type BarTab } from "../../ui";
import { client } from "../client";
import { route } from "../navigation";
import { Slot } from "../Slot";
import { ConnectionLine } from "./connection";
import { Frame } from "./page";
import { SettingsList } from "./settings";

export type HomeTab = "chats" | "workflows" | "usage" | "settings";
export const homeTab = signal<HomeTab>("chats");

const tabs: BarTab[] = [
  { value: "chats", label: "Chats", icon: "messages-square" },
  { value: "workflows", label: "Workflows", icon: "workflow" },
  { value: "usage", label: "Usage", icon: "chart-no-axes-column" },
  { value: "settings", label: "Settings", icon: "settings" },
];

function Chats() {
  const searching = signal(false);
  const leave = () => {
    setQuery("");
    searching.set(false);
  };
  effect(() => {
    if (searching() && route().name === "home") cleanup(BackHandler.on("press", () => (leave(), true)));
  });
  const selecting = computed(() => selectionSize() > 0);
  effect(() => {
    if (selecting() && route().name === "home") cleanup(BackHandler.on("press", () => (clearSelection(), true)));
  });
  return (
    <Frame
      title={selecting() ? `${selectionSize()} selected` : "Vanish"}
      onBack={selecting() ? clearSelection : searching() ? leave : null}
      heading={
        selecting() ? undefined : searching() ? (
          <View class="min-w-0 flex-1" {...searchFocus}>
            <SearchInput bare autoFocus placeholder="Search chats" accessibilityLabel="Search chats" value={query()} onChange={setQuery} />
          </View>
        ) : (
          <ConnectionLine />
        )
      }
      actions={
        selecting() ? (
          <SelectionActions />
        ) : searching() ? (
          query() ? <Button variant="ghost" size="icon" icon="x" accessibilityLabel="Clear the search" onPress={() => setQuery("")} /> : undefined
        ) : (
          <>
            <Button variant="ghost" size="icon" icon="search" accessibilityLabel="Search chats" onPress={() => searching.set(true)} />
            <ScopeMenu />
          </>
        )
      }
    >
      <SharedBar />
      <Slot name="Chats"><ThreadList /></Slot>
      <If when={!searching() && !selecting() && client().projects().length > 0}>
        <FloatingButton icon="square-pen" accessibilityLabel="New chat" onPress={newThread} />
      </If>
    </Frame>
  );
}

function Workflows() {
  // From a file to all of them, and from there to the runs.
  effect(() => {
    const at = place();
    if (at.name !== "runs") cleanup(BackHandler.on("press", () => (place.set(at.name === "file" ? { name: "files", everywhere: at.everywhere } : { name: "runs" }), true)));
  });
  return (
    <Frame title="Workflows" onBack={null} heading={<WorkflowsBar />}>
      <Slot name="Workflows"><WorkflowsPage /></Slot>
    </Frame>
  );
}

function Usage() {
  return (
    <Frame title="Usage" onBack={null} heading={<UsageBar />}>
      <View class="px-4 pt-4"><MetricTabs /></View>
      <Slot name="Usage"><UsagePage /></Slot>
    </Frame>
  );
}

export function Home() {
  const waiting = computed(() => client().waiting());
  const shown = () => tabs.map((tab) => (tab.value === "chats" && waiting() > 0 ? { ...tab, badge: waiting() } : tab));
  // Back from another tab leads to the chats before it leaves the app.
  effect(() => {
    if (homeTab() !== "chats" && route().name === "home") cleanup(BackHandler.on("press", () => (homeTab.set("chats"), true)));
  });
  return (
    <NavPage title="Vanish" headerVisible={false}>
      <View class="min-h-0 flex-1 bg-card">
        <View class="min-h-0 flex-1">
          {/* The chats keep their place while another tab shows; the others start anew. */}
          <View class={homeTab() === "chats" ? "min-h-0 flex-1" : "hidden"}><Chats /></View>
          <If when={homeTab() === "workflows"}><Workflows /></If>
          <If when={homeTab() === "usage"}><Usage /></If>
          <If when={homeTab() === "settings"}><SettingsList /></If>
        </View>
        <TabBar tabs={shown()} value={homeTab()} accessibilityLabel="Sections" onChange={(value) => homeTab.set(value as HomeTab)} />
      </View>
    </NavPage>
  );
}
