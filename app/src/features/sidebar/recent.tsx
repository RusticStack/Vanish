// The chats this window showed, latest first. A shortcut with Ctrl goes to the one before at once;
// while Ctrl stays down a list shows where letting go leads.
import { batch, cleanup, computed, effect, keymap, lifecycle, signal, Text, untracked, View } from "nsh";
import { chatKey, controlHeld, currentChat, findThread, shortcutFor, type ChatRef } from "../../shell/api";
import { cx, Icon, Kbd, ProviderIcon } from "../../ui";
import { openThread } from "./actions";
import { ago } from "./clock";
import { rowKey, sidebarData } from "./data";
import { ProjectBadge } from "./project-badge";
import { StatusMark, statusWords } from "./status";

const SHOW_AFTER = 200;
/** Chats that were not opened yet fill the list up to this. */
const LEAST = 10;
const MOST = 12;

interface Switching {
  order: readonly ChatRef[];
  at: number;
  shown: boolean;
  /** Something else than a chat is on screen, so the first of the list leads somewhere too. */
  covered: boolean;
}

let visits: readonly ChatRef[] = [];
const switching = signal<Switching | null>(null);

function visit(chat: ChatRef) {
  const key = chatKey(chat);
  visits = [chat, ...visits.filter((other) => chatKey(other) !== key)];
}

function start(by: 1 | -1): Switching | null {
  const own = visits.filter((chat) => untracked(() => findThread(chat))).slice(0, MOST);
  const known = new Set(own.map(chatKey));
  const more = own.length < LEAST ? untracked(() => sidebarData().recent(LEAST + own.length)).filter((hit) => !known.has(chatKey(hit))) : [];
  const order = [...own, ...more.slice(0, LEAST - own.length).map(({ server, thread }) => ({ server, thread }))];
  const covered = untracked(currentChat) === null;
  if (order.length < (covered ? 1 : 2)) return null;
  const last = own.length > 1 ? own.length - 1 : order.length - 1;
  return { order, at: covered ? 0 : by === 1 ? 1 : last, shown: false, covered };
}

const cancel = () => switching.set(null);

function choose({ order, covered }: Switching, index: number) {
  cancel();
  const chat = order[index];
  if (!chat || (index === 0 && !covered)) return;
  visit(chat);
  openThread(chat);
}

function commit() {
  const now = untracked(switching);
  if (now) choose(now, now.at);
}

/** The next or the previous chat of those shown last. */
export function switchRecent(by: 1 | -1) {
  const now = untracked(switching);
  if (now) return switching.set({ ...now, at: (now.at + by + now.order.length) % now.order.length, shown: true });
  const begun = start(by);
  if (!begun) return;
  const keys = shortcutFor(by === 1 ? "thread.recent.next" : "thread.recent.previous");
  const holds = untracked(controlHeld) && /\b(ctrl|mod)\+/.test(keys ?? "");
  if (holds) switching.set(begun);
  else choose(begun, begun.at);
}

/** Remembers visits, and ends the switching when Ctrl goes up. */
export function useRecent() {
  effect(() => {
    const chat = currentChat();
    if (chat) visit(chat);
  });
  const open = computed(() => switching() !== null);
  effect(() => {
    if (!open()) return;
    const timer = setTimeout(() => switching.update((now) => now && { ...now, shown: true }), SHOW_AFTER);
    const taken = new Set([shortcutFor("thread.recent.next"), shortcutFor("thread.recent.previous")]);
    const keys: Record<string, () => void> = {
      "ctrl+escape": cancel,
      escape: cancel,
      "ctrl+enter": commit,
      "ctrl+tab": () => switchRecent(1),
      "ctrl+shift+tab": () => switchRecent(-1),
    };
    for (const key of taken) if (key) delete keys[key];
    const unbind = keymap.bind(keys, { when: "always", overFocused: true });
    cleanup(() => {
      clearTimeout(timer);
      unbind();
    });
  });
  effect(() => {
    // A window that loses the focus hears no key go up: that is no choice.
    const away = lifecycle() !== "active";
    const held = controlHeld();
    if (!open()) return;
    if (away) untracked(cancel);
    else if (!held) untracked(commit);
  });
}

function Line(props: { chat: ChatRef; index: number; now: Switching; onChoose: () => void }) {
  const thread = () => findThread(props.chat);
  const details = computed(() => sidebarData().details(props.chat));
  const row = () => sidebarData().row(rowKey(props.chat)).thread;
  const status = () => row()?.status ?? "none";
  const current = () => props.index === 0 && !props.now.covered;
  const picked = () => props.index === props.now.at;
  const words = () =>
    [details()?.projectTitle, details()?.server, statusWords(status()), current() && "current", `${props.index + 1} of ${props.now.order.length}`].filter(Boolean).join(", ");
  return (
    <View
      class={cx("min-h-11 flex-row items-center gap-2.5 rounded-sm px-2 py-1.5", picked() && "bg-accent")}
      role="option"
      accessible
      accessibilityLabel={thread()?.title ?? details()?.title ?? ""}
      accessibilityValue={{ text: words() }}
      accessibilityState={{ selected: picked() }}
      accessibilityLiveRegion={picked() ? "polite" : "none"}
      focusable={false}
      onPress={props.onChoose}
    >
      <If when={details()?.projectTitle} else={<Icon name="message-square" size="sm" />}>
        {(title) => <ProjectBadge project={details()?.project} title={title()} />}
      </If>
      <View class="min-w-0 flex-1">
        <View class="min-h-5 flex-row items-center gap-1.5">
          <Text class="min-w-0 flex-1 truncate text-sm font-medium text-foreground">{thread()?.title ?? details()?.title ?? ""}</Text>
          <If when={status() === "none"} else={<StatusMark status={status()} since={row()?.statusSince} />}>
            <Text class="text-xs tabular-nums text-muted-foreground">{current() ? "Current" : ago(thread()?.updatedAt ?? Date.now(), Date.now())}</Text>
          </If>
        </View>
        <View class="min-h-4 flex-row items-center gap-1.5">
          <Text class="min-w-0 shrink truncate text-xs text-muted-foreground">{details()?.projectTitle ?? "No project"}</Text>
          <Icon name={details()?.thisMachine ? "laptop" : "server"} size="xs" />
          <Text class="min-w-0 flex-1 truncate text-xs text-muted-foreground">{details()?.server ?? ""}</Text>
          <If when={details()?.provider}>{(provider) => <ProviderIcon provider={provider()} size="sm" />}</If>
        </View>
      </View>
    </View>
  );
}

/** Drawn over the app without taking the focus: Ctrl has to be heard going up. */
export function RecentThreads() {
  return (
    <If when={switching()?.shown ? switching() : null}>
      {(now) => (
        <View class="absolute inset-0 items-center" onPressDown={cancel}>
          <View
            class="mt-[8%] max-h-[80%] w-144 max-w-[92%] overflow-hidden rounded-2xl border border-border bg-popover shadow-dialog"
            onPressDown={() => {}}
          >
            <View class="p-2" role="listbox" accessibilityLabel="Recent threads">
              <Text class="px-2 pb-1 pt-1 text-xs font-medium text-muted-foreground">Recent threads</Text>
              <Each of={now().order} key={chatKey}>
                {(chat, index) => <Line chat={chat()} index={index()} now={now()} onChoose={() => choose(untracked(now), untracked(index))} />}
              </Each>
            </View>
            <View class="flex-row items-center gap-4 border-t border-border bg-muted px-4 py-2">
              <View class="flex-row items-center gap-1.5"><Kbd label="Ctrl" /><Text class="text-xs text-muted-foreground">Release to open</Text></View>
              <View class="flex-row items-center gap-1.5"><Kbd label="Esc" /><Text class="text-xs text-muted-foreground">Cancel</Text></View>
            </View>
          </View>
        </View>
      )}
    </If>
  );
}
