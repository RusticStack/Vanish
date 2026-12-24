// How a chat's new worktree is being made: the steps, what a script writes, and what to do when
// it fails. Mounted by the chat while there is something to say.
import { cleanup, effect, signal, Text, View } from "nsh";
import { Button as Press } from "nsh/base";
import { WorktreeSetup, type SetupStep, type SetupStepState } from "vanish-native";
import { attempt, setTerminalOpen, type ChatRef } from "../../shell/api";
import { Button, cx, focusRing, Icon, Spinner, tooltip, type IconName, type IconTone } from "../../ui";
import { follow } from "./data";
import { lasting } from "./section";

const marks: Record<Exclude<SetupStepState, "running">, { icon: IconName; tone: IconTone }> = {
  waiting: { icon: "circle-dashed", tone: "muted" },
  done: { icon: "check", tone: "success" },
  skipped: { icon: "minus", tone: "muted" },
  warning: { icon: "circle-alert", tone: "warning" },
  failed: { icon: "x", tone: "destructive" },
};

function Step(props: { step: SetupStep; now: number }) {
  const waiting = () => props.step.state === "waiting" || props.step.state === "skipped";
  const mark = () => marks[props.step.state === "running" ? "waiting" : props.step.state];
  return (
    <View class="gap-1" accessible accessibilityLabel={[props.step.label, props.step.note, props.step.state].filter(Boolean).join(", ")}>
      <View class="min-h-6 flex-row items-center gap-2">
        <If when={props.step.state === "running"} else={<Icon name={mark().icon} tone={mark().tone} size="sm" />}>
          <Spinner size="sm" />
        </If>
        <Text class={cx("shrink-0 text-sm", waiting() ? "text-muted-foreground" : "text-foreground")}>{props.step.label}</Text>
        <Text class="min-w-0 flex-1 truncate text-xs text-muted-foreground">{props.step.note ?? ""}</Text>
        <If when={props.step.startedAt}>{(from) => <Text class="shrink-0 text-xs tabular-nums text-muted-foreground">{lasting(from(), props.step.endedAt ?? props.now)}</Text>}</If>
      </View>
      <If when={props.step.output.length > 0}>
        <View class={cx("ml-6 rounded-md px-2 py-1.5", props.step.state === "failed" ? "bg-destructive/8" : "bg-muted")}>
          <Each of={props.step.output} key={(_, index) => index}>
            {(line) => <Text class="truncate font-mono text-2xs text-muted-foreground">{line()}</Text>}
          </Each>
        </View>
      </If>
    </View>
  );
}

export function WorktreeSetupCard(props: {
  chat: ChatRef;
  /** Sends the same message in the project's own folder instead. Left out: it cannot. */
  onWorkLocally?: () => void;
}) {
  let source: WorktreeSetup;
  const state = follow(
    () => ({ server: props.chat.server, thread: props.chat.thread }),
    (at) => (source = new WorktreeSetup(at.server, at.thread)),
  );
  const open = signal(false);
  const details = signal(false);
  const now = signal(Date.now());
  effect(() => {
    if (!state()?.running) return;
    now.set(Date.now());
    const timer = setInterval(() => now.set(Date.now()), 1000);
    cleanup(() => clearInterval(timer));
  });
  // What went well needs one line.
  const folded = () => !!state()?.finished && !open();
  const locally = () => {
    void source.cancel().catch(() => {});
    props.onWorkLocally?.();
  };
  return (
    <If when={state()}>
      {(setup) => (
        <View class="gap-1 rounded-xl border border-border bg-card p-3" role="group" accessible={false} accessibilityLabel="Worktree setup" testID="worktree-setup">
          <If
            when={setup().finished}
            else={
              <If when={setup().title}>
                {(title) => <Text class={cx("text-sm font-medium", setup().failed ? "text-destructive-foreground" : "text-foreground")} role="header">{title()}</Text>}
              </If>
            }
          >
            <Press class={cx("min-h-6 flex-row items-center gap-2 rounded-md", focusRing)} expanded={open()} accessibilityLabel={setup().summary} onPress={() => open.update((on) => !on)}>
              <Icon name={setup().failed ? "circle-alert" : "check"} tone={setup().failed ? "warning" : "success"} size="sm" />
              <Text class="min-w-0 flex-1 truncate text-sm text-muted-foreground">{setup().summary}</Text>
              <Icon name={open() ? "chevron-down" : "chevron-right"} size="xs" />
            </Press>
          </If>
          <If when={!folded()}>
              <Each of={setup().steps} key={(step) => step.id}>
                {(step) => <Step step={step()} now={now()} />}
              </Each>
              <If when={setup().error}>{(error) => <Text class="text-xs text-destructive-foreground">{error()}</Text>}</If>
              <If when={details()}>
                <View class="gap-1 rounded-lg bg-muted px-3 py-2">
                  <Each of={setup().facts} key={(fact) => fact.label}>
                    {(fact) => (
                      <View class="flex-row gap-3">
                        <Text class="w-14 text-xs text-muted-foreground">{fact().label}</Text>
                        <View class="min-w-0 flex-1" tooltip={tooltip(fact().value)}>
                          <Text class="truncate font-mono text-xs text-foreground">{fact().value}</Text>
                        </View>
                      </View>
                    )}
                  </Each>
                </View>
              </If>
              <View class="flex-row flex-wrap gap-1">
                <Button variant="ghost-muted" size="xs" icon={details() ? "chevron-down" : "chevron-right"} label="Details" expanded={details()} onPress={() => details.update((on) => !on)} />
                <If when={!!setup().terminal}>
                  <Button variant="ghost-muted" size="xs" icon="square-terminal" label="Open terminal" onPress={() => setTerminalOpen(true)} />
                </If>
                <If when={!!props.onWorkLocally && setup().begun && !setup().finished}>
                  <Button variant="ghost-muted" size="xs" icon="laptop" label="Work locally" onPress={locally} />
                </If>
                <If when={setup().running && setup().begun}>
                  <Button variant="ghost-muted" size="xs" icon="x" label="Cancel" onPress={() => void attempt("Could not cancel the setup", source.cancel())} />
                </If>
              </View>
          </If>
        </View>
      )}
    </If>
  );
}
