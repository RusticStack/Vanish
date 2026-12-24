// Stands in place of the composer in a subagent that its provider runs by itself.
import { announce, cleanup, computed, effect, signal, Text, View } from "nsh";
import { ChatAlone, type ChatMember } from "vanish-native";
import { navigate, type ChatRef } from "../../shell/api";
import { Button, Icon, ProviderIcon } from "../../ui";
import { short } from ".";

/** The chat's own state while nobody can write to it, else null. */
export function aloneChat(chat: () => ChatRef | null) {
  const alone = signal<ChatMember | null>(null);
  effect(() => {
    const now = chat();
    if (!now) {
      alone.set(null);
      return;
    }
    const source = new ChatAlone(now.server, now.thread);
    alone.set(source.now());
    const stop = source.onChange((member) => alone.set(member));
    return () => {
      stop();
      source.dispose();
    };
  });
  return alone;
}

const words: Record<ChatMember["state"], string> = {
  queued: "Starting",
  running: "Working",
  waiting: "Waiting",
  idle: "Idle",
  completed: "Completed",
  failed: "Failed",
  stopped: "Stopped",
};

// Narrower than this there is no room for the note.
const NOTE = 640;

export function SubagentBar(props: { server: string; member: ChatMember }) {
  const now = signal(Date.now());
  const width = signal(0);
  const member = () => props.member;
  const counts = computed(() => (member().state === "running" || member().state === "waiting") && member().startedAt != null);
  effect(() => {
    if (!counts()) return;
    now.set(Date.now());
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
  const said = computed(() => `${member().model} subagent: ${word()}`);
  let first = true;
  effect(() => {
    const text = said();
    if (!first) announce(text);
    first = false;
  });
  cleanup(() => (first = true));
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
        <Text class="min-w-0 shrink truncate text-sm font-medium text-foreground">{member().model}</Text>
        <Text class="shrink-0 text-sm text-muted-foreground tabular-nums">{status()}</Text>
        <View class="flex-1" />
        <If when={width() >= NOTE}>
          <Text class="shrink-0 text-sm text-muted-foreground">Runs on its own</Text>
        </If>
        <If when={member().parent}>
          {(parent) => <Button variant="ghost" size="sm" icon="corner-left-up" label="Open parent" onPress={() => navigate({ name: "chat", chat: { server: props.server, thread: parent() } })} />}
        </If>
      </View>
    </View>
  );
}
