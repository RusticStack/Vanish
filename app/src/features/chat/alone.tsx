// Stands in place of the composer in a subagent that its provider runs by itself.
import { announce, cleanup, computed, effect, lifecycle, linkedSignal, signal, Text, untracked, View } from "nsh";
import { ChatAlone, type ChatLone } from "vanish-native";
import { navigate, type ChatRef } from "../../shell/api";
import { instanceState } from "../../shell/instance";
import { Button, cx, Icon, ProviderIcon } from "../../ui";

/** The chat's own state while nobody can write to it, else null. */
export function aloneChat(chat: () => ChatRef | null) {
  const lone = computed(() => {
    const now = chat();
    if (!now) return null;
    const source = new ChatAlone(now.server, now.thread);
    return untracked(() => instanceState(source, () => source.now()));
  });
  effect(() => {
    const followed = lone();
    if (followed) cleanup(followed.end);
  });
  return computed(() => lone()?.state() ?? null);
}

export function takesMessages(chat: ChatRef) {
  const source = new ChatAlone(chat.server, chat.thread);
  const alone = source.now();
  source.dispose();
  return alone === null;
}

const words: Record<ChatLone["state"], string> = {
  queued: "Starting",
  running: "Working",
  waiting: "Waiting",
  idle: "Idle",
  completed: "Completed",
  failed: "Failed",
  stopped: "Stopped",
};

/** "5s", "2m", "1h 02m", from ten hours on "12h". */
function short(ms: number) {
  const seconds = Math.max(0, Math.floor(ms / 1000));
  if (seconds < 60) return `${seconds}s`;
  const minutes = Math.floor(seconds / 60);
  if (minutes < 60) return `${minutes}m`;
  const hours = Math.floor(minutes / 60);
  return hours < 10 ? `${hours}h ${String(minutes % 60).padStart(2, "0")}m` : `${hours}h`;
}

// Narrower than these the note goes, the state stands below the name, and the button is an icon.
const NOTE = 640;
const ONE_LINE = 560;
const PARENT = 320;

export function SubagentBar(props: { chat: ChatRef; member: ChatLone }) {
  const width = signal(Infinity);
  const member = () => props.member;
  const counts = computed(() => (member().state === "running" || member().state === "waiting") && member().startedAt != null);
  const ticks = computed(() => counts() && lifecycle() !== "background");
  const now = linkedSignal(() => (ticks(), Date.now()));
  effect(() => {
    if (!ticks()) return;
    const timer = setInterval(() => now.set(Date.now()), 1000);
    return () => clearInterval(timer);
  });
  const word = computed(() => member().needs ?? words[member().state]);
  const status = () => {
    const { startedAt, endedAt, state } = member();
    if (startedAt == null) return word();
    if (counts()) return `${word()} ${short(now() - startedAt)}`;
    return state === "completed" && endedAt != null ? `Completed in ${short(endedAt - startedAt)}` : word();
  };
  const said = computed(() => `${[member().model, member().effort].filter(Boolean).join(", ")} subagent: ${word()}`);
  let first = true;
  effect(() => {
    const text = said();
    if (!first) announce(text);
    first = false;
  });
  return (
    <View class="items-center px-6 pb-4">
      <View
        class="min-h-12 w-full max-w-184 select-none flex-row items-center gap-3 rounded-2xl border border-border bg-card py-2 pl-5 pr-2"
        role="group"
        accessibilityLabel={said()}
        onLayout={(event) => width.set(event.bounds.size.width)}
      >
        <If when={member().provider} else={<Icon name="bot" />}>
          {(provider) => <ProviderIcon provider={provider()} />}
        </If>
        <View class={cx("min-w-0 flex-1", width() < ONE_LINE ? "gap-0.5" : "flex-row items-center gap-3")}>
          <View class="min-w-0 shrink flex-row items-center gap-1.5">
            <Text class="min-w-0 shrink truncate text-sm font-medium text-foreground">{member().model}</Text>
            <If when={member().effort}>{(effort) => <Text class="shrink-0 text-sm text-muted-foreground">{effort()}</Text>}</If>
          </View>
          <Text class={cx("shrink-0 tabular-nums text-muted-foreground", width() < ONE_LINE ? "text-xs" : "text-sm")}>{status()}</Text>
        </View>
        <If when={width() >= NOTE}>
          <Text class="shrink-0 text-sm text-muted-foreground">Runs on its own</Text>
        </If>
        <If when={member().parent}>
          {(parent) => (
            <Button
              variant="ghost"
              size={width() < PARENT ? "icon-sm" : "sm"}
              icon="corner-left-up"
              label={width() < PARENT ? undefined : "Open parent"}
              accessibilityLabel="Open parent"
              hint={width() < PARENT ? "Open parent" : undefined}
              onPress={() => navigate({ name: "chat", chat: { server: props.chat.server, thread: parent() } })}
            />
          )}
        </If>
      </View>
    </View>
  );
}
