// How much of an account's limits is used, and when they start over.
import { Text, View } from "nsh";
import { Icon, Progress, SettingsRow } from "../../../ui";
import type { Account, UsageWindow } from "./data";
import { Section } from "./parts";
import { resetText } from "./words";

const tone = (percent: number) => (percent >= 90 ? "destructive" : percent >= 75 ? "warning" : "primary");

/** One limit as a bar with its share and its reset time. */
export function LimitRow(props: { window: UsageWindow; now: number }) {
  const used = () => Math.min(100, Math.max(0, Math.round(props.window.usedPercent)));
  return (
    <View class="gap-1.5 px-4 py-2" accessibilityLabel={`${props.window.label}: ${used()}% used. ${resetText(props.window.resetsAt, props.now) ?? ""}`}>
      <View class="flex-row items-center gap-3">
        <Text class="min-w-0 flex-1 text-sm text-foreground truncate">{props.window.label}</Text>
        {used() >= 90 ? <Icon name="triangle-alert" size="sm" tone="warning" /> : null}
        <Text class="text-sm font-medium text-foreground">{`${used()}% used`}</Text>
      </View>
      <Progress accessibilityLabel={`${props.window.label} used`} value={used()} tone={tone(used())} />
      {resetText(props.window.resetsAt, props.now) ? (
        <Text class="text-xs text-muted-foreground">{resetText(props.window.resetsAt, props.now)}</Text>
      ) : null}
    </View>
  );
}

export function Limits(props: { account: Account; now: number }) {
  const limits = () => props.account.limits;
  const missing = () => {
    const value = limits();
    if (!value) return "Known after the next check.";
    if (value.needsUsageAccess) return "Allow usage access above to see the limits.";
    if (value.unavailable?.reason === "unsupported") return "This provider's program does not report limits.";
    if (value.unavailable) return value.unavailable.message ?? "The program did not report its limits. They are asked for again with the next check.";
    return value.windows.length === 0 ? "This plan has no limits to show." : null;
  };
  return (
    <Section title="Limits">
      <If when={missing()} else={
        <Each of={limits()?.windows ?? []} key={(window) => window.id}>
          {(window) => <LimitRow window={window()} now={props.now} />}
        </Each>
      }>
        <SettingsRow title="No limits shown" description={missing() ?? undefined} />
      </If>
    </Section>
  );
}
