// Making a worktree for a new chat, step by step.
import { Text, View } from "nsh";
import type { ChatSetup, ChatSetupStage } from "vanish-native";
import { openSurface, setTerminalOpen } from "../../shell/api";
import { Button, cx, Icon, Spinner, type IconName } from "../../ui";
import { clock, elapsed, LineIcon, prose } from "./parts";
import { act, type ChatView } from "./view";

const looks: Record<ChatSetupStage["status"], { icon: IconName; tint: string; text: string }> = {
  done: { icon: "check", tint: "tint-muted-foreground", text: "text-muted-foreground" },
  running: { icon: "loader-circle", tint: "tint-foreground", text: "text-foreground" },
  failed: { icon: "x", tint: "tint-destructive", text: "text-destructive-foreground" },
  warning: { icon: "circle-alert", tint: "tint-warning", text: "text-warning-foreground" },
  skipped: { icon: "minus", tint: "tint-muted-foreground", text: "text-muted-foreground" },
  pending: { icon: "circle", tint: "tint-muted-foreground", text: "text-muted-foreground" },
};

const Counting = (props: { since: number }) => {
  const now = clock();
  return <Text class="text-xs text-muted-foreground tabular-nums">{elapsed(now() - props.since)}</Text>;
};

function Stage(props: { stage: ChatSetupStage; failed: boolean }) {
  const look = () => looks[props.stage.status];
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
        <If when={props.stage.startedAt != null && props.stage.status !== "skipped" && props.stage.status !== "pending"}>
          <If
            when={props.stage.endedAt == null}
            else={<Text class="text-xs text-muted-foreground tabular-nums">{elapsed((props.stage.endedAt ?? 0) - (props.stage.startedAt ?? 0))}</Text>}
          >
            <Counting since={props.stage.startedAt ?? 0} />
          </If>
        </If>
      </View>
      <If when={props.stage.output.length > 0}>
        <View class={cx("ml-8 mt-1 h-[84px] overflow-hidden rounded-md border px-2.5 py-1.5", props.failed ? "border-destructive/20 bg-destructive/16" : "border-border bg-code")}>
          <Text class={cx("font-mono text-2xs leading-[18px]", props.failed ? "text-destructive-foreground" : "text-muted-foreground")}>{props.stage.output.join("\n")}</Text>
        </View>
      </If>
    </View>
  );
}

function Facts(props: { setup: ChatSetup }) {
  const facts = () =>
    [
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

export function Setup(props: { view: ChatView; setup: ChatSetup }) {
  const details = () => props.view.kept("setup", false);
  const title = () => (props.setup.phase === "failed" ? "Worktree setup failed" : props.setup.phase === "cancelled" ? "Worktree setup cancelled" : null);
  return (
    <View class="w-full" role="region" accessibilityLabel="Worktree setup">
      <If when={title() && !props.setup.embedded}>
        <View class="mb-2 mt-1 min-h-6 select-none flex-row items-center border-b border-border pb-1">
          <Text class={cx("flex-1 text-sm", props.setup.phase === "failed" ? "text-destructive-foreground" : "text-muted-foreground")} role="header">
            {title()!}
          </Text>
          <If when={props.setup.startedAt != null && props.setup.endedAt != null}>
            <Text class="text-xs text-muted-foreground tabular-nums">{elapsed((props.setup.endedAt ?? 0) - (props.setup.startedAt ?? 0))}</Text>
          </If>
        </View>
      </If>
      <Each of={props.setup.stages} key={(stage) => stage.label}>
        {(stage) => <Stage stage={stage()} failed={stage().status === "failed" || stage().status === "warning"} />}
      </Each>
      <If when={props.setup.error}>{(error) => <Text class="ml-8 py-1 text-xs text-muted-foreground">{error()}</Text>}</If>
      <View class="ml-6 select-none flex-row items-center gap-0.5 pt-1">
        <Button variant="ghost-muted" size="xs" icon={details()() ? "chevron-down" : "chevron-right"} label="Details" expanded={details()()} onPress={() => (props.view.hold(), details().set(!details()()))} />
        <If when={props.setup.terminal}>
          {(terminal) => (
            <Button
              variant="ghost-muted"
              size="xs"
              icon="square-terminal"
              label="Open terminal"
              onPress={() => {
                if (props.view.embedded) openSurface("terminal", { resource: terminal() });
                else setTerminalOpen(true);
              }}
            />
          )}
        </If>
        <If when={props.setup.phase === "running"}>
          <Button variant="ghost-muted" size="xs" icon="x" label="Cancel" onPress={() => void act(props.view, "Could not cancel the setup.", props.view.feed.cancelSetup())} />
        </If>
      </View>
      <If when={details()()}><Facts setup={props.setup} /></If>
    </View>
  );
}
