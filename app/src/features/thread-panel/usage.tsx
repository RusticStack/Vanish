// How much of the provider's limits and of the chat's context is used.
import { Text, View } from "nsh";
import { navigate } from "../../shell/api";
import { cx, focusRing, Icon, ProviderIcon, tooltip } from "../../ui";
import type { ContextWindow, Limit, LimitGroup, Tone, Usage } from "./data";
import { isToggled, toggleLimits } from "./state";

const inks = { error: "text-destructive-foreground", warning: "text-warning-foreground" };
const ink = (tone: Tone) => (tone === null ? "text-foreground" : inks[tone]);
const washes = { error: "bg-destructive/15", warning: "bg-warning/15" };
const bars = { error: "bg-destructive", warning: "bg-warning" };
const paces = { ahead: "Ahead of pace", on: "On pace", under: "Under pace" };

function duration(ms: number) {
  const minutes = Math.max(1, Math.round(ms / 60_000));
  if (minutes < 60) return `${minutes}m`;
  const hours = Math.floor(minutes / 60);
  if (hours < 24) return minutes % 60 ? `${hours}h ${minutes % 60}m` : `${hours}h`;
  return hours % 24 ? `${Math.floor(hours / 24)}d ${hours % 24}h` : `${Math.floor(hours / 24)}d`;
}

function clock(time: number, now: number) {
  const date = new Date(time);
  const hour = date.getHours();
  const said = `${hour % 12 || 12}:${String(date.getMinutes()).padStart(2, "0")} ${hour < 12 ? "AM" : "PM"}`;
  return time - now < 24 * 3_600_000 ? said : `${["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"][date.getDay()]} ${said}`;
}

function explain(limit: Limit, showUsed: boolean) {
  const now = Date.now();
  return [
    `${limit.label}: ${limit.shown}% ${showUsed ? "used" : "left"}`,
    limit.account,
    limit.pace && limit.timeLeft !== null ? `${paces[limit.pace]} · ${limit.timeLeft}% of the window left` : null,
    limit.resetsAt !== null && limit.resetsAt > now ? `Resets in ${duration(limit.resetsAt - now)} · ${clock(limit.resetsAt, now)}` : null,
  ].filter(Boolean).join("\n");
}

function LimitRow(props: { limit: Limit; showUsed: boolean }) {
  return (
    <View
      class={cx("min-h-8 flex-row items-center justify-between gap-2 overflow-hidden rounded-md bg-muted px-2 py-1 hover:bg-accent", focusRing)}
      role="link"
      focusable
      accessible
      accessibilityLabel={explain(props.limit, props.showUsed).replaceAll("\n", ". ")}
      tooltip={tooltip(explain(props.limit, props.showUsed), undefined, "left")}
      onPress={() => navigate({ name: "usage" })}
    >
      <View class={cx("absolute inset-y-0 left-0", props.limit.tone ? washes[props.limit.tone] : "bg-foreground/10")} style={{ width: `${props.limit.shown}%` }} />
      {props.limit.tick === null ? null : <View class="absolute inset-y-1.5 w-px bg-foreground/50" style={{ left: `${Math.min(99, Math.max(1, props.limit.tick))}%` }} />}
      <Text class="min-w-0 flex-1 truncate text-xs text-foreground">{props.limit.account ? `${props.limit.label} · ${props.limit.account}` : props.limit.label}</Text>
      <Text class={cx("shrink-0 text-xs font-medium tabular-nums", ink(props.limit.tone))}>{`${props.limit.shown}%`}</Text>
    </View>
  );
}

function Group(props: { group: LimitGroup; showUsed: boolean }) {
  // A weekly limit says enough by itself, so such a group starts closed.
  const open = () => isToggled(props.group.key) === props.group.weekly;
  return (
    <View class="gap-1">
      <View
        class={cx("min-h-7 flex-row items-center gap-2 rounded-md px-2 hover:bg-accent", focusRing)}
        role="button"
        focusable
        accessible
        accessibilityLabel={`${props.group.label} limits`}
        accessibilityValue={{ text: props.group.summary.map((limit) => `${limit.label} ${limit.shown}% ${props.showUsed ? "used" : "left"}`).join(", ") }}
        accessibilityState={{ expanded: open() }}
        onPress={() => toggleLimits(props.group.key)}
      >
        <If when={props.group.provider}>{(provider) => <ProviderIcon provider={provider()} />}</If>
        <Text class="min-w-0 shrink truncate text-sm text-foreground">{props.group.label}</Text>
        <Text class="min-w-0 flex-1 truncate text-xs text-muted-foreground">
          {props.group.account ?? (open() ? (props.group.accounts > 1 ? `${props.group.accounts} accounts` : "") : props.group.weekly ? (props.group.summary[0]?.label ?? "") : "")}
        </Text>
        {open() ? null : (
          <View class="shrink-0 flex-row items-center gap-2">
            <Each of={props.group.summary} key={(limit) => limit.id}>
              {(limit) => <Text class={cx("text-xs tabular-nums", ink(limit().tone))}>{`${limit().shown}%`}</Text>}
            </Each>
            <If when={props.group.more > 0}><Text class="text-xs text-muted-foreground">{`+${props.group.more}`}</Text></If>
          </View>
        )}
        <Icon name={open() ? "chevron-down" : "chevron-right"} size="xs" />
      </View>
      <If when={open()}>
        <View class="gap-1 px-2 pb-1">
          <Each of={props.group.limits} key={(limit) => limit.id}>
            {(limit) => <LimitRow limit={limit()} showUsed={props.showUsed} />}
          </Each>
        </View>
      </If>
    </View>
  );
}

export function UsageRows(props: { usage: Usage }) {
  return (
    <View class="gap-0.5">
      <Each of={props.usage.groups} key={(group) => group.key}>
        {(group) => <Group group={group()} showUsed={props.usage.showUsed} />}
      </Each>
      <If when={props.usage.groups.length === 0 ? props.usage.unavailable : null}>
        {(reason) => (
          <View class="min-h-7 flex-row items-center gap-2 px-2" accessible accessibilityLabel={`Limits unavailable. ${reason()}`} tooltip={tooltip(reason(), undefined, "left")}>
            <Text class="flex-1 text-xs text-muted-foreground">Limits</Text>
            <Text class="text-xs text-muted-foreground">Unavailable</Text>
          </View>
        )}
      </If>
    </View>
  );
}

/** "840", "84k", "1.2M". */
export function tokens(count: number) {
  if (count < 1000) return `${count}`;
  if (count < 1_000_000) return `${Math.round(count / 1000)}k`;
  return `${Math.round(count / 100_000) / 10}M`;
}

const exact = (count: number) => String(count).replace(/\B(?=(\d{3})+$)/g, ",");

export function ContextRow(props: { context: ContextWindow }) {
  const tone = (): Tone => {
    const percent = props.context.percent;
    return percent === null ? null : percent >= 90 ? "error" : percent >= 80 ? "warning" : null;
  };
  const tick = () => {
    const { compactAt, max } = props.context;
    return compactAt !== null && max !== null && compactAt > 0 && compactAt < max ? (compactAt / max) * 100 : null;
  };
  const value = () => (props.context.max === null ? tokens(props.context.used) : `${tokens(props.context.used)} / ${tokens(props.context.max)}`);
  const details = () => {
    const { used, max, percent, input, cached, output, compactAt } = props.context;
    return [
      percent === null ? `Context: ${tokens(used)} tokens used` : `Context: ${percent}% used`,
      max === null ? null : `${exact(used)} of ${exact(max)} tokens`,
      input === null ? null : cached ? `Input: ${exact(input)}, ${exact(cached)} cached` : `Input: ${exact(input)}`,
      output === null ? null : `Output: ${exact(output)}`,
      compactAt ? `Compacts by itself at ${tokens(compactAt)} tokens` : null,
    ].filter(Boolean).join("\n");
  };
  return (
    <View
      class={cx("min-h-7 flex-row items-center gap-3 rounded-md px-2 hover:bg-accent", focusRing)}
      focusable
      accessible
      accessibilityLabel={details().replaceAll("\n", ". ")}
      tooltip={tooltip(details(), undefined, "left")}
    >
      <Text class="text-xs text-muted-foreground">Context</Text>
      <View class={cx("h-0.75 min-w-12 flex-1 rounded-full bg-muted-foreground/24", props.context.percent === null && "opacity-0")}>
        <View class={cx("h-full rounded-full", tone() ? bars[tone()!] : "bg-muted-foreground")} style={{ width: `${props.context.percent ?? 0}%` }} />
        {tick() === null ? null : <View class="absolute -top-0.75 h-2.25 w-px bg-foreground/75" style={{ left: `${tick() ?? 0}%` }} />}
      </View>
      <Text class={cx("shrink-0 text-xs font-medium tabular-nums", ink(tone()))}>{value()}</Text>
    </View>
  );
}
