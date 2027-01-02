// The last reply stays put while the host releases the provider session behind it.
import { computed, linkedSignal, signal, Text, View } from "nsh";
import { Button as Press } from "nsh/base";
import { attempt, shortcutFor } from "../../shell/api";
import { Button, cx, focusRing, Icon, onPhone, Popover, type IconName } from "../../ui";
import type { AgentLine, Composing } from "./data";

const marks: Record<AgentLine["tone"], { icon: IconName; tint: string }> = {
  finished: { icon: "circle-check", tint: "tint-muted-foreground" },
  working: { icon: "circle-dashed", tint: "tint-info-foreground" },
  waiting: { icon: "clock", tint: "tint-warning-foreground" },
  failed: { icon: "circle-alert", tint: "tint-destructive-foreground" },
  stopped: { icon: "circle-stop", tint: "tint-muted-foreground" },
  unknown: { icon: "circle-help-filled", tint: "tint-muted-foreground" },
};

export function AgentStatus(props: { line: AgentLine; data: Composing }) {
  const after = computed(() => props.line.releaseAfterRun);
  const open = linkedSignal(() => (after(), false));
  const releasing = signal(false);
  const mark = () => marks[props.line.tone];
  const text = () => [props.line.title, props.line.detail].filter(Boolean).join(" · ");
  const release = async () => {
    const run = after();
    if (!run || releasing()) return;
    releasing.set(true);
    open.set(false);
    await attempt("Could not release session", props.data.releaseSession(run));
    releasing.set(false);
  };
  return (
    <View class="w-full flex-row items-center" testID="agent-status">
      <Popover
        title="Agent session"
        open={open()}
        onOpenChange={open.set}
        placement="top"
        align="start"
        width="sm"
        trigger={
          <Press
            class={cx("min-w-0 max-w-full flex-row items-center gap-1.5 rounded-md px-1 hover:bg-accent active:bg-accent", onPhone() ? "h-12" : "h-8", focusRing)}
            accessibilityLabel={`${text()}. Agent session details`}
          >
            <Icon name={mark().icon} size="sm" class={mark().tint} />
            <Text class="shrink-0 text-xs font-medium text-foreground">{props.line.title}</Text>
            <If when={props.line.detail}>
              <Text class="min-w-0 shrink truncate text-xs text-muted-foreground">· {props.line.detail}</Text>
            </If>
            <Icon name="info" size="xs" class="tint-muted-foreground" />
          </Press>
        }
      >
        <View class="gap-2">
          <Text class="text-sm font-medium">{text()}</Text>
          <Text class="text-sm leading-relaxed text-muted-foreground">{props.line.explanation}</Text>
          <If when={after()}>
            <Button label="Release session" icon="cpu" variant="outline" keys={shortcutFor("thread.releaseSession")} disabled={releasing()} onPress={() => void release()} />
          </If>
        </View>
      </Popover>
    </View>
  );
}
