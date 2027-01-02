// A chat with what stands around it: thread panel, terminal drawer and right panel. In the main window
// and in one of its own.
import { computed, linkedSignal, signal, View, windowSize, type JSX, type Signal } from "nsh";
import { titleBar } from "nsh/desktop";
import { Chat } from "../features/chat";
import { DeviceHost } from "../features/device";
import { BrowserHost } from "../features/preview";
import { TerminalDrawer } from "../features/terminal";
import { ScriptCommands, ThreadPanel } from "../features/thread-panel";
import { Button, Popover, Sheet, Split, SplitPanel } from "../ui";
import { chatColumn } from "./appearance";
import type { ChatRef } from "./client";
import { registerCommands, runCommand } from "./commands";
import { shortcutFor } from "./keys/engine";
import { panel, panelWidth, setPanelOpen, setPanelWidth } from "./panels";
import { NewThreadHero } from "./projects";
import { Reply } from "./Reply";
import { RightPanel } from "./RightPanel";
import { setSetting, setting } from "./settings";
import { Slot } from "./Slot";

/** A chat, or the new one of a project. */
export interface Target {
  chat: ChatRef | null;
  server: string;
  projectId: string | null;
}

// The thread panel is a card beside the chat: how wide, how far from the edge and from the chat.
const CARD = 280;
const EDGE = 12;
const CLEAR = 32;
/** What the chat keeps on each side, and how narrow the card may make it. */
const PADDING = 48;
// At 1280 the default sidebar and the card still leave 600 for the conversation.
const NARROWEST = 600;
// Below this width the right panel lies over the app instead of beside it.
const NARROW = 980;
const MIN_PANEL = 360;
// The handles between the panes.
const HANDLES = 2;
export const MAIN_BESIDE_PANEL = 360;
/** What the chat keeps beside a panel that opens by itself. */
const MAIN_UNASKED = 480;

/** The room the chat gives up on the right. It stays in the middle while there is room for both. */
function besideCard(width: number) {
  const right = width - CARD - EDGE - CLEAR;
  const chat = Math.max(0, Math.min(chatColumn(), width - PADDING * 2, right - PADDING));
  const left = Math.max(PADDING, Math.min((width - chat) / 2, right - chat));
  return Math.max(0, width - left * 2 - chat);
}

/** Where the thread panel goes: beside the chat, or floating over it where there is no room. */
export interface Card {
  beside: () => boolean;
  floating: Signal<boolean>;
  /** How wide the chat is with what stands beside it. */
  width: Signal<number>;
}

/** `there`: a chat is on screen. */
export function useCard(there: () => boolean): Card {
  const width = signal(windowSize().width);
  const beside = computed(() => !panel().open && width() >= PADDING + NARROWEST + CLEAR + CARD + EDGE);
  const floating = linkedSignal<boolean>(() => (beside(), false));
  registerCommands([
    {
      id: "threadPanel.toggle",
      title: "Toggle thread panel",
      icon: "panels-top-left",
      enabled: there,
      run: () => (beside() ? setSetting("threadPanelOpen", !setting("threadPanelOpen")) : floating.set(!floating())),
    },
  ]);
  return { beside, floating, width };
}

function CardButton(props: { selected: boolean; onPress?: () => void }) {
  return (
    <Button
      variant="ghost"
      size="icon-sm"
      icon="panels-top-left"
      accessibilityLabel="Toggle thread panel"
      hint="Toggle thread panel"
      keys={shortcutFor("threadPanel.toggle")}
      selected={props.selected}
      onPress={props.onPress}
    />
  );
}

/** Shows and hides the thread panel; where there is no room for it, it opens from here. */
export function CardToggle(props: { card: Card; target: Target | null }) {
  return (
    <If
      when={props.card.beside()}
      else={
        <Popover
          open={props.card.floating()}
          onOpenChange={(open) => props.card.floating.set(open)}
          align="end"
          padding="none"
          class="rounded-2xl"
          trigger={<CardButton selected={props.card.floating()} />}
        >
          <If when={props.target}>
            {(target) => (
              <View style={{ maxHeight: windowSize().height - 96 }}>
                <Slot name="Thread panel">
                  <ThreadPanel chat={target().chat} server={target().server} projectId={target().projectId} floating />
                </Slot>
              </View>
            )}
          </If>
        </Popover>
      }
    >
      <CardButton selected={setting("threadPanelOpen")} onPress={() => runCommand("threadPanel.toggle")} />
    </If>
  );
}

export function PanelButtons() {
  return (
    <View class="flex-row items-center gap-1">
      <Button variant="ghost" size="icon-sm" icon="panel-bottom" accessibilityLabel="Toggle terminal" hint="Toggle terminal" keys={shortcutFor("terminal.toggle")} selected={panel().terminal} onPress={() => runCommand("terminal.toggle")} />
      <Button variant="ghost" size="icon-sm" icon="panel-right" accessibilityLabel="Toggle right panel" hint="Toggle right panel" keys={shortcutFor("rightPanel.toggle")} selected={panel().open} onPress={() => runCommand("rightPanel.toggle")} />
    </View>
  );
}

/** The chat, its composer and the thread panel. */
export function ChatPane(props: { target: Target; card: Card }) {
  const target = () => props.target;
  const card = () => setting("threadPanelOpen") && props.card.beside();
  return (
    // The chat and composer move over, so the card covers neither.
    <View class="min-h-0 flex-1" style={{ paddingRight: card() ? besideCard(props.card.width()) : 0 }} onLayout={(event) => props.card.width.set(event.bounds.size.width)}>
      <If
        when={target().chat !== null}
        else={
          <Slot name="New thread">
            <View class="flex-1 justify-end">
              <NewThreadHero server={target().server} projectId={target().projectId} />
            </View>
          </Slot>
        }
      >
        <Slot name="Chat">
          <Chat chat={target().chat} server={target().server} projectId={target().projectId} />
        </Slot>
      </If>
      <Slot name="Composer">
        <Reply chat={target().chat} server={target().server} projectId={target().projectId} panelFits={() => panelFits(props.card.width())} />
      </Slot>
      {/* A new chat keeps its question and composer in the middle. */}
      <If when={target().chat === null}>
        <View class="flex-1" />
      </If>
      <ScriptCommands chat={target().chat} server={target().server} projectId={target().projectId} />
      <If when={card()}>
        <View class="absolute bottom-2 right-3 top-2">
          <Slot name="Thread panel">
            <ThreadPanel chat={target().chat} server={target().server} projectId={target().projectId} />
          </Slot>
        </View>
      </If>
      <Slot name="Browser">
        <BrowserHost chat={target().chat} server={target().server} projectId={target().projectId} />
      </Slot>
      <Slot name="Device">
        <DeviceHost chat={target().chat} server={target().server} projectId={target().projectId} />
      </Slot>
    </View>
  );
}

/** Whether a panel can open by itself beside a chat that is this wide now. */
const panelFits = (width: number) => windowSize().width >= NARROW && width - HANDLES - Math.max(MIN_PANEL, Math.min(panelWidth(), width - MAIN_BESIDE_PANEL - HANDLES)) >= MAIN_UNASKED;

/** Its children over the terminal drawer. */
export function WithDrawer(props: { chat: ChatRef | null; there: boolean; children?: JSX.Element }) {
  const terminal = () => panel().terminal && props.there;
  return (
    <Split axis="vertical">
      <SplitPanel minSize={200}>{props.children}</SplitPanel>
      <SplitPanel size={setting("terminalHeight")} minSize={180} fixed visible={terminal()} onResize={(event) => setSetting("terminalHeight", event.size)}>
        <If when={terminal()}>
          <View class="min-h-0 flex-1 border-t border-border" role="region" accessibilityLabel="Terminal drawer">
            <Slot name="Terminal">
              <TerminalDrawer chat={props.chat} />
            </Slot>
          </View>
        </If>
      </SplitPanel>
    </Split>
  );
}

/** Where the right panel goes: beside the chat, instead of it, or over it. `left` is the width that is taken before the chat. */
export function usePanelPlace(left: () => number) {
  const narrow = () => windowSize().width < NARROW;
  const beside = () => panel().open && !narrow();
  const maximized = () => beside() && panel().maximized;
  const most = () => windowSize().width - left() - MAIN_BESIDE_PANEL - HANDLES;
  return {
    beside,
    maximized,
    over: () => panel().open && narrow(),
    // The panel gives way first, so that it never reaches past the window.
    resized: setPanelWidth,
    size: () => Math.max(MIN_PANEL, Math.min(panelWidth(), most())),
    least: MIN_PANEL,
    most: () => (maximized() ? null : Math.max(MIN_PANEL, most())),
  };
}

/** The right panel where it lies over the chat. */
export function PanelSheet(props: { open: boolean }) {
  return (
    <Sheet open={props.open} onOpenChange={setPanelOpen} title="Right panel" bare>
      <View class="min-h-0 flex-1 bg-background" style={{ paddingTop: titleBar().height }}>
        <Slot name="Right panel">
          <RightPanel sheet />
        </Slot>
      </View>
    </Sheet>
  );
}
