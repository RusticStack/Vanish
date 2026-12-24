// The start of an agent's workflow: its script, and above it how its agents do. The chat that
// started it knows them.
import { computed, effect, signal, Text, View } from "nsh";
import type { ChatScript } from "vanish-native";
import { type ChatRef } from "../../shell/api";
import { sideThreadPlace } from "../../shell/side-threads";
import { Button, cx, focusRing, Icon } from "../../ui";
import { openAgents, type Agents, type FamilyRow } from "../subagents/data";
import { Elapsed, Mark, openRow, RowExtras } from "../subagents/parts";
import { Markdown } from "./markdown";
import { ModelSwitch, NewSession } from "./prompt";
import { once, type ChatView } from "./view";

/** The script is cut to this until it is unfolded. */
const LOW = 176;

/** With a longer fence than any in the script. */
function fenced(script: string) {
  const fence = "`".repeat(Math.max(2, ...(script.match(/`+/g) ?? []).map((run) => run.length)) + 1);
  return `${fence}javascript\n${script}\n${fence}`;
}

const words = [
  ["busy", "working"],
  ["done", "done"],
  ["failed", "failed"],
  ["quiet", "stopped"],
] as const;

/** "3 agents · 1 working · 2 done" */
function counted(members: readonly FamilyRow[]): string {
  const counts = words.map(([tone, word]) => ({ word, count: members.filter((member) => member.tone === tone).length }));
  return [members.length === 1 ? "1 agent" : `${members.length} agents`, ...counts.filter(({ count }) => count > 0).map(({ count, word }) => `${count} ${word}`)].join(" · ");
}

function Member(props: { server: string; row: FamilyRow; agents: Agents }) {
  return (
    <RowExtras
      server={props.server}
      row={props.row}
      stop={props.agents.stop}
      trigger={
        <View
          class={cx("min-w-0 flex-row items-center gap-2.5 rounded-md px-2 py-1.5", props.row.thread != null && cx("hover:bg-accent/60", focusRing))}
          role={props.row.thread != null ? "button" : undefined}
          accessibilityLabel={props.row.title}
          accessibilityValue={{ text: props.row.attention ?? props.row.status }}
          onPress={props.row.thread != null ? (event) => openRow(props.server, props.row, sideThreadPlace(event.modifiers.control)) : undefined}
        >
          <Mark row={props.row} class="border-background" />
          <View class="min-w-0 flex-1">
            <Text class="truncate text-xs font-medium text-foreground">{props.row.title}</Text>
            <If when={props.row.detail}>
              {(detail) => <Text class={cx("truncate text-2xs", props.row.tone === "failed" ? "text-destructive-foreground" : "text-muted-foreground")}>{detail()}</Text>}
            </If>
          </View>
          <Elapsed row={props.row} class="text-xs" />
          <If when={props.row.thread != null}><Icon name="chevron-right" size="sm" /></If>
        </View>
      }
    />
  );
}

/** The workflow as the chat that started it has it. */
function Told(props: { chat: ChatRef; own: string }) {
  const chat = once(() => props.chat);
  const agents = openAgents(chat);
  // The row of the workflow, and those below it.
  const rows = computed(() => {
    const all = agents.rows.keys().flatMap((key) => agents.rows.row(key) ?? []);
    const at = all.findIndex((row) => row.kind === "workflow" && row.thread === props.own);
    if (at < 0) return [];
    const end = all.findIndex((row, index) => index > at && row.depth <= all[at]!.depth);
    return all.slice(at, end < 0 ? undefined : end);
  });
  const members = computed(() => rows().filter((row) => row.kind === "member"));
  // Here nothing is folded.
  effect(() => {
    for (const row of rows()) if (row.open === false) agents.toggle(row.key, true);
  });
  return (
    <>
      <View class="min-w-0 flex-row items-start gap-2">
        <Icon name="workflow" size="sm" class="mt-0.5" />
        <View class="min-w-0 flex-1 gap-0.5">
          <Text class="text-2xs font-medium text-muted-foreground">Workflow started</Text>
          <Text class="truncate text-sm font-medium text-foreground" role="header">{rows()[0]?.title ?? "Workflow"}</Text>
        </View>
        <If when={members().length > 0}><Text class="text-2xs tabular-nums text-muted-foreground" accessibilityLiveRegion="polite">{counted(members())}</Text></If>
      </View>
      <View>
        <Each of={rows().slice(1)} key={(row) => row.key}>
          {(row) => (
            <If when={row().kind === "phase"} else={<Member server={chat.server} row={row()} agents={agents} />}>
              <View class="flex-row items-baseline gap-2 px-2 pb-0.5 pt-1" role="header">
                <Text class="min-w-0 truncate text-2xs font-medium text-muted-foreground">{row().title}</Text>
                <Text class="text-2xs tabular-nums text-muted-foreground">{`${row().settled}/${row().members}`}</Text>
              </View>
            </If>
          )}
        </Each>
      </View>
    </>
  );
}

export function Opening(props: { view: ChatView; script: ChatScript }) {
  const full = signal(0);
  const open = () => props.view.kept(`message:${props.script.id}`, false);
  const long = () => full() > LOW;
  const cut = () => long() && !open()();
  const above = computed<ChatRef | null>(() => {
    const { origin } = props.view.state();
    return origin?.kind === "subagent" && props.view.chat ? { server: origin.server ?? props.view.chat.server, thread: origin.id } : null;
  }, { equals: (a, b) => a?.server === b?.server && a?.thread === b?.thread });
  return (
    <View class="w-full gap-3 px-1 py-0.5" role="group" accessibilityLabel="Workflow started">
      <If when={props.script.fresh}><NewSession /></If>
      <If when={above()}>{(chat) => <Told chat={chat()} own={props.view.chat!.thread} />}</If>
      <View class="items-start gap-1.5">
        <View class="w-full overflow-hidden" style={{ maxHeight: cut() ? LOW : undefined }}>
          <View class="shrink-0" onLayout={(event) => full.set(event.bounds.size.height)}>
            <Markdown view={props.view} text={fenced(props.script.text)} voice="agent" runs={false} item={props.script.id} />
          </View>
          <If when={cut()}><View class="pointer-events-none absolute inset-x-0 bottom-0 h-7 bg-gradient-to-t from-background to-background/0" /></If>
        </View>
        <If when={long()}>
          <Button
            variant="ghost-muted"
            size="xs"
            label={open()() ? "Show less" : "Show full script"}
            expanded={open()()}
            class="select-none"
            onPress={() => {
              props.view.hold();
              open().set(!open()());
            }}
          />
        </If>
      </View>
      <View class="items-end"><ModelSwitch words={props.script.modelSwitch} /></View>
    </View>
  );
}
