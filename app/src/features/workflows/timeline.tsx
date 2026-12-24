// The steps of a run as it went: a mark on the rail for each, what came of it and how long it took.
import { List, Text, View } from "nsh";
import { Button as Press } from "nsh/base";
import { findThread } from "../../shell/api";
import { cx, focusRing, Icon, onPhone, phone, ProviderIcon } from "../../ui";
import type { RunStory, WorkflowAgent, WorkflowLine, WorkflowLineTone } from "./data";
import { agentChat } from "./open";
import { Chip } from "./parts";
import { duration, lasted, stepTime, wholeSeconds } from "./words";

/** The middle of a step's row, where its mark sits on the rail. */
const MIDDLE = onPhone() ? 22 : 16;

const rings: Record<WorkflowLineTone, string> = {
  working: "border-info",
  input: "border-warning border-dashed",
  quiet: "border-muted-foreground/60",
  done: "border-muted-foreground/45",
  failed: "border-destructive",
  ended: "border-muted-foreground/60",
};
const dots: Partial<Record<WorkflowLineTone, string>> = { working: "bg-info", input: "bg-warning", quiet: "bg-muted-foreground/60" };
const small: Record<WorkflowLineTone, string> = {
  working: "border-info bg-info",
  input: "border-warning bg-warning",
  quiet: "border-muted-foreground/50 bg-background",
  done: "border-transparent bg-muted-foreground/45",
  failed: "border-destructive bg-destructive",
  ended: "border-muted-foreground/50 bg-background",
};
const verbs: Record<WorkflowLineTone, string> = {
  working: "text-info-foreground",
  input: "text-warning-foreground",
  quiet: "text-muted-foreground",
  done: "text-muted-foreground",
  failed: "text-destructive-foreground",
  ended: "text-muted-foreground",
};

/** What the agent of a step that is under way does now: it may need a person. */
export function agentNow(server: string, agent: WorkflowAgent | null | undefined): { text: string; asks: boolean } | null {
  const thread = agent && findThread(agentChat(server, agent));
  if (!thread) return null;
  if (thread.attention === "question") return { text: "Asks you", asks: true };
  if (thread.attention === "approval") return { text: "waits for your approval", asks: true };
  return { text: "working", asks: false };
}

/** Until a sleep ends. */
export const wakes = (at: number, now: number) => (at > now ? `wakes in ${duration(wholeSeconds(at - now))}` : "about to wake");

function Mark(props: { tone: WorkflowLineTone }) {
  return (
    <View class="size-5 shrink-0 items-center justify-center">
      <View class={cx("size-[18px] items-center justify-center rounded-full border-[1.6px] bg-background", rings[props.tone])}>
        <If when={dots[props.tone]}>{(color) => <View class={cx("size-[7px] rounded-full", color())} />}</If>
        <If when={props.tone === "done"}>
          <Icon name="check" size="xs" />
        </If>
        <If when={props.tone === "failed"}>
          <Text class="text-[11px] font-bold leading-none text-destructive-foreground">!</Text>
        </If>
        <If when={props.tone === "ended"}>
          <View class="h-[1.6px] w-[7px] rounded-full bg-muted-foreground" />
        </If>
      </View>
    </View>
  );
}

function Line(props: {
  server: string;
  line: WorkflowLine;
  now: number;
  first: boolean;
  /** Nothing comes after it: the run is over. */
  last: boolean;
  picked: boolean;
  /** The part beside the lines shows it. */
  current: boolean;
  onPick: () => void;
}) {
  const under = () => props.line.endedAt == null;
  const agent = () => (under() ? agentNow(props.server, props.line.agent) : null);
  const tone = (): WorkflowLineTone => (agent()?.asks ? "input" : props.line.tone);
  const verb = () => {
    if (props.line.wakesAt != null) return wakes(props.line.wakesAt, props.now);
    return agent()?.text ?? props.line.verb;
  };
  const provider = () => (props.line.agent ? findThread(agentChat(props.server, props.line.agent))?.provider : undefined);
  const time = () => (["question", "pause", "end"].includes(props.line.kind) ? "" : stepTime(lasted(props.line.startedAt, props.line.endedAt, props.now)));
  const bright = () => props.picked || props.current || tone() === "working" || tone() === "input";
  return (
    <Press
      class={cx("group w-full flex-row items-center gap-2.5 rounded-lg pr-2", focusRing, props.line.inside ? cx("min-h-7 pl-6", phone("min-h-10")) : cx("min-h-8", phone("min-h-11")))}
      disabled={props.line.kind === "fork"}
      selected={props.picked}
      accessibilityLabel={[props.line.name, verb() ?? props.line.note, time()].filter(Boolean).join(", ")}
      onPress={props.onPick}
    >
      <View class={cx("absolute inset-y-0 left-6 right-0 rounded-lg", props.picked ? "bg-accent" : props.line.kind !== "fork" && "group-hover:bg-accent/60")} />
      <If when={!(props.first && props.last)}>
        <View class="absolute left-[9px] w-0.5 bg-border" style={props.last ? { top: 0, height: props.line.inside ? 8 : MIDDLE } : { top: props.first ? MIDDLE : 0, bottom: 0 }} />
      </If>
      <If when={props.line.inside} else={<Mark tone={tone()} />}>
        <View class={cx("absolute left-[9px] top-0 h-[15px] w-5 rounded-bl-md border-b-2 border-l-2 border-border", phone("h-[21px]"))} />
        <View class="size-5 shrink-0 items-center justify-center">
          <View class={cx("size-2.5 rounded-full border-2", small[tone()])} />
        </View>
      </If>
      <View class="min-w-0 flex-1 flex-row items-center gap-2">
        <View class={cx("min-w-0 flex-row items-center gap-1.5", props.line.note ? "max-w-[60%] shrink-0" : "shrink")}>
          <If when={provider()}>{(name) => <ProviderIcon provider={name()} size="sm" />}</If>
          <If when={props.line.workflow}>{(name) => <Chip workflow={name()} />}</If>
          <Text class={cx("min-w-0 shrink truncate text-sm", bright() ? "font-medium text-foreground" : "text-foreground/75")}>{props.line.name}</Text>
        </View>
        <Text class={cx("min-w-0 flex-1 truncate text-xs", props.line.tone === "failed" ? "text-destructive-foreground" : "text-muted-foreground")}>{props.line.note ?? ""}</Text>
      </View>
      <If when={verb()}>{(text) => <Text class={cx("max-w-[40%] shrink-0 truncate text-xs", verbs[tone()])}>{text()}</Text>}</If>
      <Text class="min-w-12 shrink-0 text-right text-xs tabular-nums text-muted-foreground">{time()}</Text>
      <View class="w-3 shrink-0">
        <Icon name="chevron-right" size="xs" tone={props.picked ? "foreground" : "muted"} class={props.picked || props.current ? "opacity-100" : "opacity-0"} />
      </View>
    </Press>
  );
}

export function Timeline(props: {
  server: string;
  story: RunStory;
  now: number;
  /** The run is over. */
  ended: boolean;
  picked: string | null;
  current: string | null;
  /** Scrolls with what is around it. */
  flat: boolean;
  class?: string;
  onPick: (key: string) => void;
}) {
  const keys = () => props.story.lines.keys();
  return (
    <List
      each={keys()}
      estimatedItemSize={onPhone() ? 44 : 32}
      viewport={props.flat ? "parent" : "own"}
      class={props.class}
      contentClass={props.flat ? "" : "py-4 pl-5 pr-3"}
      role="list"
      accessibilityLabel="Steps so far"
      testID="workflow-steps"
      footer={
        <If when={!props.ended && keys().length > 0}>
          <View class="ml-[9px] h-5 w-0 border-l-2 border-dashed border-border" />
        </If>
      }
    >
      {(key, index) => (
        <If when={props.story.lines.row(key())}>
          {(line) => (
            <Line
              server={props.server}
              line={line()}
              now={props.now}
              first={index() === 0}
              last={props.ended && index() === keys().length - 1}
              picked={props.picked === key()}
              current={props.current === key()}
              onPick={() => props.onPick(key())}
            />
          )}
        </If>
      )}
    </List>
  );
}
