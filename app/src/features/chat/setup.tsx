// Making a worktree for a new chat, step by step.
import { Text, View } from "nsh";
import type { ChatSetup, ChatSetupStage } from "vanish-native";
import { attempt, client, findThread, navigate } from "../../shell/api";
import { showTerminal } from "../../shell/terminals";
import { Button, cx, Icon, Spinner, type IconName } from "../../ui";
import { Counting, LineIcon, prose, took } from "./parts";
import type { ChatView } from "./view";

const looks: Record<ChatSetupStage["status"], { icon: IconName; tint: string; text: string }> = {
  done: { icon: "check", tint: "tint-muted-foreground", text: "text-muted-foreground" },
  running: { icon: "loader-circle", tint: "tint-foreground", text: "text-foreground" },
  failed: { icon: "x", tint: "tint-destructive", text: "text-destructive-foreground" },
  warning: { icon: "circle-alert", tint: "tint-warning", text: "text-warning-foreground" },
  skipped: { icon: "minus", tint: "tint-muted-foreground", text: "text-muted-foreground" },
  pending: { icon: "circle", tint: "tint-muted-foreground", text: "text-muted-foreground" },
};

/** How long it took, or runs already. */
function Duration(props: { view: ChatView; from?: number | null; to?: number | null; running: boolean }) {
  return (
    <If when={props.from != null && (props.to != null || props.running)}>
      <If when={props.to == null} else={<Text class="text-xs text-muted-foreground tabular-nums">{took((props.to ?? 0) - (props.from ?? 0))}</Text>}>
        <Counting view={props.view} since={props.from ?? 0} />
      </If>
    </If>
  );
}

const LINES = 4;

/** The last lines a setup script printed. Always as high, so nothing below moves. */
const Tail = (props: { lines: readonly string[]; failed: boolean }) => (
  <View class={cx("mb-1 ml-8 rounded-md border px-2.5 py-1.5", props.failed ? "border-destructive/20 bg-destructive/16" : "border-border bg-code")}>
    <Each of={Array.from({ length: LINES }, (_, at) => props.lines[props.lines.length - LINES + at] ?? "")} key={(_, at) => at}>
      {(line) => <Text class={cx("truncate font-mono text-2xs leading-[18px]", props.failed ? "text-destructive-foreground" : "text-muted-foreground")}>{line() || " "}</Text>}
    </Each>
  </View>
);

function Stage(props: { view: ChatView; stage: ChatSetupStage; setup: ChatSetup }) {
  const look = () => looks[props.stage.status];
  const waits = () => props.stage.status === "pending" || props.stage.status === "skipped";
  const right = () => {
    if (props.stage.status === "running" && props.stage.percent != null) return `${Math.round(props.stage.percent)}%`;
    return props.stage.detail ?? (props.stage.status === "skipped" ? "skipped" : null);
  };
  return (
    <View class={cx("w-full", props.stage.status === "pending" && "opacity-40")}>
      <View class="min-h-6 select-none flex-row items-center gap-1.5 px-0.5 py-0.5" accessible accessibilityLabel={`${props.stage.label}, ${props.stage.status}`}>
        <LineIcon name={look().icon} tint={look().tint}>
          <If when={props.stage.status === "running"} else={<Icon name={look().icon} class={look().tint} />}>
            <Spinner size="md" label={props.stage.label} />
          </If>
        </LineIcon>
        <Text class={cx("min-w-0 shrink truncate", prose, look().text)}>{props.stage.label}</Text>
        <View class="flex-1" />
        <If when={right()}>{(right) => <Text class="max-w-[50%] shrink truncate text-xs text-muted-foreground tabular-nums">{right()}</Text>}</If>
        <If when={!waits()}>
          {/* A step that the end of the setup cut off ended with it. */}
          <Duration view={props.view} from={props.stage.startedAt} to={props.stage.endedAt ?? props.setup.endedAt} running={props.setup.phase === "running"} />
        </If>
      </View>
      <If when={props.stage.output.length > 0 && (props.stage.status === "running" || props.stage.status === "failed")}>
        <Tail lines={props.stage.output} failed={props.stage.status === "failed"} />
      </If>
    </View>
  );
}

/** What became of a setup that is over, in one line under the agent's work. */
function Summary(props: { view: ChatView; setup: ChatSetup }) {
  const failed = () => props.setup.phase !== "done" || props.setup.scriptFailed;
  const look = () => looks[failed() ? "failed" : "done"];
  return (
    <View class="min-h-6 select-none flex-row items-center gap-1.5 px-0.5 py-0.5">
      <LineIcon name={look().icon} tint={look().tint} />
      <Text class={cx("min-w-0 flex-1 truncate", prose, look().text)}>{outcome(props.setup)}</Text>
      <Duration view={props.view} from={props.setup.startedAt} to={props.setup.endedAt} running={false} />
    </View>
  );
}

function Facts(props: { view: ChatView; setup: ChatSetup }) {
  const project = () => {
    const { chat } = props.view;
    const thread = chat && findThread(chat);
    return client().projects().find((project) => project.server === chat?.server && project.id === thread?.projectId)?.path;
  };
  const facts = () =>
    [
      ["Project", project()],
      ["Branch", props.setup.branch],
      ["Base", props.setup.base],
      ["Path", props.setup.path],
      ["Setup", props.setup.script],
    ].filter((fact): fact is [string, string] => Boolean(fact[1]));
  return (
    <View class="ml-8 gap-1 py-1">
      <Each of={facts()} key={([name]) => name}>
        {(fact) => (
          <View class="flex-row gap-3">
            <Text class="w-12 shrink-0 select-none text-xs text-muted-foreground">{fact()[0]}</Text>
            <Text class="min-w-0 flex-1 truncate font-mono text-xs text-foreground/85">{fact()[1]}</Text>
          </View>
        )}
      </Each>
    </View>
  );
}

const outcomes: Record<ChatSetup["phase"], string> = {
  running: "Setting up worktree…",
  done: "Worktree ready",
  failed: "Worktree setup failed",
  cancelled: "Worktree setup cancelled",
};
const outcome = (setup: ChatSetup) => (setup.phase === "done" && setup.scriptFailed ? "Worktree ready, setup script failed" : outcomes[setup.phase]);

export function Setup(props: { view: ChatView; setup: ChatSetup }) {
  const details = () => props.view.kept("setup", false);
  const running = () => props.setup.phase === "running";
  const short = () => props.setup.embedded && !running();
  const script = () => props.setup.stages.find((stage) => stage.output.length > 0);
  const goLocal = async () => {
    const { chat, feed } = props.view;
    const made = await feed.workLocally();
    // The worktree was ready first: the chat goes on in it.
    if (made && chat) navigate({ name: "chat", chat: { server: chat.server, thread: made } });
  };
  return (
    <View class="w-full" role="region" accessibilityLabel="Worktree setup">
      <If when={!props.setup.embedded && (props.setup.phase === "failed" || props.setup.phase === "cancelled")}>
        <View class="mb-2 mt-1 min-h-6 select-none flex-row items-center border-b border-border px-1 pb-1">
          <Text class={cx("flex-1", prose, props.setup.phase === "failed" ? "text-destructive-foreground" : "text-muted-foreground")} role="header">
            {outcome(props.setup)}
          </Text>
          <Duration view={props.view} from={props.setup.startedAt} to={props.setup.endedAt} running={false} />
        </View>
      </If>
      <If when={short()} else={
        <Each of={props.setup.stages} key={(stage) => stage.label}>
          {(stage) => <Stage view={props.view} stage={stage()} setup={props.setup} />}
        </Each>
      }>
        <Summary view={props.view} setup={props.setup} />
      </If>
      <If when={props.setup.phase === "failed" && props.setup.error}>{(error) => <Text class="ml-8 mt-1 text-xs text-muted-foreground">{error()}</Text>}</If>
      <View class="ml-6 select-none flex-row items-center gap-0.5 pt-1">
        <Button variant="ghost-muted" size="xs" icon={details()() ? "chevron-down" : "chevron-right"} label="Details" expanded={details()()} onPress={() => (props.view.hold(), details().set(!details()()))} />
        <If when={props.setup.scriptStarted ? props.setup.terminal : null}>
          {(terminal) => (
            <Button
              variant="ghost-muted"
              size="xs"
              icon="square-terminal"
              label="Open terminal"
              onPress={() => {
                if (props.view.chat) showTerminal(props.view.chat, terminal());
              }}
            />
          )}
        </If>
        <If when={props.setup.canGoLocal && !props.setup.checking && props.setup.phase !== "done"}>
          <Button
            variant="ghost-muted"
            size="xs"
            icon="laptop"
            label="Work locally"
            hint="Start in the project folder instead of a new worktree"
            onPress={() => void attempt("Could not start the chat in the project folder", goLocal())}
          />
        </If>
        <If when={running() && !props.setup.checking}>
          <Button variant="ghost-muted" size="xs" icon="x" label="Cancel" onPress={() => void attempt("Could not cancel the setup", props.view.feed.cancelSetup())} />
        </If>
      </View>
      <If when={details()()}>
        <Facts view={props.view} setup={props.setup} />
        <If when={short() && props.setup.scriptFailed ? script() : null}>
          {(stage) => (
            <>
              <If when={stage().detail}>{(detail) => <Text class="mb-1 ml-8 text-xs text-muted-foreground tabular-nums">{detail()}</Text>}</If>
              <Tail lines={stage().output} failed />
            </>
          )}
        </If>
      </If>
    </View>
  );
}
