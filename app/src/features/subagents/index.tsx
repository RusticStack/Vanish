// The right panel's subagents: everything a chat started, as a tree, with how it stands.
import { cleanup, computed, List, signal, Text, View } from "nsh";
import { ChatFamily, type ChatMember } from "vanish-native";
import { chatKey, liveValue, navigate, openSurface, setting, type ChatRef, type PanelProps } from "../../shell/api";
import { cx, EmptyState, focusRing, Icon, ProviderIcon, tooltip } from "../../ui";

type State = ChatMember["state"];

const works = (member: ChatMember) => member.needs != null || member.state === "queued" || member.state === "running" || member.state === "waiting";

const looks: Record<State, { word: string; dot: string; text: string }> = {
  queued: { word: "Queued", dot: "bg-info", text: "text-info-foreground" },
  running: { word: "Running", dot: "bg-info", text: "text-info-foreground" },
  waiting: { word: "Waiting", dot: "bg-info", text: "text-info-foreground" },
  idle: { word: "Idle", dot: "bg-muted-foreground/50", text: "text-muted-foreground" },
  completed: { word: "Done", dot: "bg-success", text: "text-muted-foreground" },
  failed: { word: "Failed", dot: "bg-destructive", text: "text-destructive-foreground" },
  stopped: { word: "Stopped", dot: "bg-muted-foreground/60", text: "text-muted-foreground" },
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

function ago(ms: number) {
  const minutes = Math.floor(ms / 60_000);
  if (minutes < 1) return "just now";
  if (minutes < 60) return `${minutes}m ago`;
  const hours = Math.floor(minutes / 60);
  return hours < 24 ? `${hours}h ago` : `${Math.floor(hours / 24)}d ago`;
}

const INDENT = 20;
const DEEPEST = 3;

function MemberRow(props: { member: ChatMember; server: string; now: number }) {
  const member = () => props.member;
  const look = () => looks[member().state];
  const time = () => {
    const started = member().startedAt;
    if (started == null) return null;
    if (works(member())) return short(props.now - started);
    return member().endedAt == null ? null : short(member().endedAt! - started);
  };
  // What is over says only how long it took; a failure is named.
  const word = () => (works(member()) || member().state === "failed" || time() === null ? (member().needs ?? look().word) : null);
  const open = (other: boolean) => {
    const chat: ChatRef = { server: props.server, thread: member().thread };
    if ((setting("sideThreadOpenTarget") === "panel") !== other) openSurface("thread", { chat, title: member().title });
    else navigate({ name: "chat", chat });
  };
  const level = () => Math.min(member().level, DEEPEST);
  return (
    <View
      role="button"
      class={cx("w-full select-none flex-row items-center gap-2.5 rounded-md py-1.5 pr-1.5 hover:bg-accent/60", focusRing)}
      style={{ paddingLeft: 8 + level() * INDENT }}
      accessibilityLabel={`${member().title}, ${member().needs ?? look().word}`}
      onPress={(event) => open(event.modifiers.control)}
    >
      <If when={level() > 0}><View class="absolute bottom-1/2 top-0 w-2.5 rounded-bl-md border-b border-l border-border" style={{ left: 8 + level() * INDENT - 12 }} /></If>
      <View class="size-6 items-center justify-center rounded-full border border-border bg-muted">
        <If when={member().provider} else={<Icon name="bot" size="sm" />}>{(provider) => <ProviderIcon provider={provider()} size="sm" />}</If>
        <View class={cx("absolute -bottom-0.5 -right-0.5 size-2 rounded-full ring-2 ring-background", member().needs != null ? "bg-info" : look().dot)} />
      </View>
      <View class="min-w-0 flex-1 gap-0.5">
        <View class="flex-row items-center gap-1.5">
          <Text class="min-w-0 shrink truncate text-sm font-medium text-foreground">{member().title}</Text>
          <If when={member().children > 0}>
            <View class="flex-row items-center gap-0.5" tooltip={tooltip(`Started ${member().children} subagent${member().children === 1 ? "" : "s"}`)}>
              <Icon name="git-fork" size="xs" />
              <Text class="text-2xs text-muted-foreground tabular-nums">{String(member().children)}</Text>
            </View>
          </If>
          <View class="flex-1" />
          <Text class="shrink-0 text-2xs text-muted-foreground tabular-nums">
            <If when={word()}>{(word) => <Text class={cx(member().needs != null ? "font-medium text-info-foreground" : look().text)}>{word()}</Text>}</If>
            {[word() && time() ? " · " : "", time() ?? ""].join("")}
          </Text>
        </View>
        <View class="flex-row items-center gap-1.5">
          <Text class="shrink-0 text-2xs text-muted-foreground">{member().model}</Text>
          <If when={member().branch}>
            {(branch) => (
              <View class="max-w-28 shrink flex-row items-center gap-0.5">
                <Icon name="git-branch" size="xs" />
                <Text class="min-w-0 shrink truncate font-mono text-2xs text-muted-foreground">{branch()}</Text>
              </View>
            )}
          </If>
          <If when={member().detail} else={<View class="flex-1" />}>
            {(detail) => <Text class={cx("min-w-0 flex-1 truncate text-2xs", member().state === "failed" ? "text-destructive-foreground" : "text-muted-foreground")}>{`· ${detail()}`}</Text>}
          </If>
          <If when={!works(member())}><Text class="shrink-0 text-2xs text-muted-foreground tabular-nums">{ago(props.now - member().changedAt)}</Text></If>
        </View>
      </View>
    </View>
  );
}

function Tree(props: { chat: ChatRef }) {
  const family = new ChatFamily(props.chat.server, props.chat.thread);
  cleanup(() => family.dispose());
  const members = liveValue({ now: () => family.now(), onChange: (listener) => family.onChange(listener) });
  const keys = computed(() => members().map((member) => member.thread));
  const byKey = computed(() => new Map(members().map((member) => [member.thread, member] as const)));
  const working = computed(() => members().some(works));

  // Running ones count seconds, the others only minutes.
  const now = signal(Date.now());
  const timer = setInterval(() => {
    if (working() || Date.now() - now() >= 60_000) now.set(Date.now());
  }, 1000);
  cleanup(() => clearInterval(timer));

  const counted = () => {
    const count = (test: (member: ChatMember) => boolean) => members().filter(test).length;
    const total = members().length;
    return [
      [count(works), "working"],
      [count((member) => !works(member) && member.state === "completed"), "done"],
      [count((member) => !works(member) && member.state === "failed"), "failed"],
      [count((member) => !works(member) && member.state === "stopped"), "stopped"],
      [count((member) => !works(member) && member.state === "idle"), "idle"],
    ]
      .filter(([many]) => many !== 0)
      .map(([many, word]) => `${many} ${word}`)
      .concat(`${total} subagent${total === 1 ? "" : "s"}`)
      .join(" · ");
  };
  return (
    <If when={keys().length > 0} else={<EmptyState icon="bot" title="No subagents yet" description="Subagents this thread starts appear here." />}>
      <View class="min-h-0 flex-1">
        <List each={keys()} keyExtractor={(key) => key} class="flex-1" contentClass="p-1.5" estimatedItemSize={48} fadingEdgeLength={24} role="list" accessibilityLabel="Subagents">
          {(key) => <If when={byKey().get(key())}>{(member) => <MemberRow member={member()} server={props.chat.server} now={now()} />}</If>}
        </List>
        <View class="select-none border-t border-border px-2.5 py-1.5">
          <Text class="text-2xs text-muted-foreground tabular-nums">{counted()}</Text>
        </View>
      </View>
    </If>
  );
}

export function SubagentsPanel(props: PanelProps) {
  return (
    <Each of={props.chat ? [props.chat] : []} key={chatKey}>
      {(chat) => <Tree chat={chat()} />}
    </Each>
  );
}
