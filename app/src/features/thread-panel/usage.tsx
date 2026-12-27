// How much of the provider's limits and of the chat's context is used, and what the chat used so far.
import { Text, untracked, View } from "nsh";
import { chatKey, clockTime, navigate, setting, type ChatRef } from "../../shell/api";
import { dollars, tokens as figure } from "../../shell/figures";
import { cx, focusRing, Icon, phone, ProviderIcon, tooltip } from "../../ui";
import { followUsed, type LimitTone, type PanelContext, type PanelLimit, type PanelLimits, type ThreadUsed } from "./data";
import { isToggled, toggleLimits } from "./state";

type Tone = LimitTone | null | undefined;
const inks = { error: "text-destructive-foreground", warning: "text-warning-foreground" };
export const ink = (tone: Tone) => (tone == null ? "text-foreground" : inks[tone]);
const washes = { error: "bg-destructive/15", warning: "bg-warning/15" };
export const bars = { error: "bg-destructive", warning: "bg-warning" };
const paces = { ahead: "Ahead of pace", on: "On pace", under: "Under pace" };

// Limits read as what is used or as what is left, as the user chose.
const showsUsed = () => setting("usageLimitsShowUsed");
const shown = (left: number) => (showsUsed() ? 100 - left : left);
const word = () => (showsUsed() ? "used" : "left");

function duration(ms: number) {
  const minutes = Math.max(1, Math.round(ms / 60_000));
  if (minutes < 60) return `${minutes}m`;
  const hours = Math.floor(minutes / 60);
  if (hours < 24) return minutes % 60 ? `${hours}h ${minutes % 60}m` : `${hours}h`;
  return hours % 24 ? `${Math.floor(hours / 24)}d ${hours % 24}h` : `${Math.floor(hours / 24)}d`;
}

const clock = (time: number, now: number) =>
  time - now < 24 * 3_600_000 ? clockTime(time) : `${new Date(time).toLocaleDateString(undefined, { weekday: "short" })} ${clockTime(time)}`;

function explain(limit: PanelLimit) {
  const now = Date.now();
  return [
    `${limit.label}: ${shown(limit.left)}% ${word()}`,
    limit.pace != null && limit.timeLeft != null ? `${paces[limit.pace]} · ${limit.timeLeft}% of the window left` : null,
    limit.resetsAt != null && limit.resetsAt > now ? `Resets in ${duration(limit.resetsAt - now)} · ${clock(limit.resetsAt, now)}` : null,
  ].filter(Boolean).join("\n");
}

function LimitRow(props: { limit: PanelLimit }) {
  return (
    <View
      class={cx("min-h-8 flex-row items-center justify-between gap-2 overflow-hidden rounded-md bg-muted px-2 py-1 hover:bg-accent", phone("min-h-12"), focusRing)}
      role="link"
      focusable
      accessible
      accessibilityLabel={explain(props.limit).replaceAll("\n", ". ")}
      tooltip={tooltip(explain(props.limit), undefined, "left")}
      onPress={() => navigate({ name: "usage" })}
    >
      <View class={cx("absolute inset-y-0 left-0", props.limit.tone ? washes[props.limit.tone] : "bg-foreground/10")} style={{ width: `${shown(props.limit.left)}%` }} />
      <If when={props.limit.timeLeft != null}>
        <View class="absolute inset-y-1.5 w-px bg-foreground/50" style={{ left: `${Math.min(99, Math.max(1, shown(props.limit.timeLeft ?? 0)))}%` }} />
      </If>
      <Text class="min-w-0 flex-1 truncate text-xs text-foreground">{props.limit.label}</Text>
      <Text class={cx("shrink-0 text-xs font-medium tabular-nums", ink(props.limit.tone))}>{`${shown(props.limit.left)}%`}</Text>
    </View>
  );
}

function Limits(props: { limits: PanelLimits }) {
  // A weekly limit says enough by itself, so it starts folded.
  const open = () => isToggled(props.limits.label) === props.limits.weekly;
  const summary = () => props.limits.summary.map((at) => props.limits.limits[at]!);
  return (
    <View class="gap-1">
      <View
        class={cx("min-h-7 flex-row items-center gap-2 rounded-md px-2 hover:bg-accent", phone("min-h-12"), focusRing)}
        role="button"
        focusable
        accessible
        accessibilityLabel={`${props.limits.label} limits`}
        accessibilityValue={{ text: summary().map((limit) => `${limit.label} ${shown(limit.left)}% ${word()}`).join(", ") }}
        accessibilityState={{ expanded: open() }}
        onPress={() => toggleLimits(props.limits.label)}
      >
        <If when={props.limits.provider}>{(provider) => <ProviderIcon provider={provider()} />}</If>
        <Text class="min-w-0 shrink truncate text-sm text-foreground">{props.limits.label}</Text>
        <Text class="min-w-0 flex-1 truncate text-xs text-muted-foreground">{!open() && props.limits.weekly ? (summary()[0]?.label ?? "") : ""}</Text>
        <If when={!open()}>
          <View class="shrink-0 flex-row items-center gap-2">
            <Each of={summary()} key={(limit) => limit.id}>
              {(limit) => <Text class={cx("text-xs tabular-nums", ink(limit().tone))}>{`${shown(limit().left)}%`}</Text>}
            </Each>
            <If when={props.limits.more > 0}><Text class="text-xs text-muted-foreground">{`+${props.limits.more}`}</Text></If>
          </View>
        </If>
        <Icon name={open() ? "chevron-down" : "chevron-right"} size="xs" />
      </View>
      <If when={open()}>
        <View class="gap-1 px-2 pb-1">
          <Each of={props.limits.limits} key={(limit) => limit.id}>{(limit) => <LimitRow limit={limit()} />}</Each>
        </View>
      </If>
    </View>
  );
}

/** Why there are no numbers. The Usage page says more. */
function Notice(props: { label: string; state: string; text: string }) {
  return (
    <View
      class={cx("min-h-7 flex-row items-center gap-2 rounded-md px-2 hover:bg-accent", phone("min-h-12"), focusRing)}
      role="link"
      focusable
      accessible
      accessibilityLabel={`${props.label} ${props.state.toLowerCase()}. ${props.text}`}
      tooltip={tooltip(props.text, undefined, "left")}
      onPress={() => navigate({ name: "usage" })}
    >
      <Text class="flex-1 text-xs text-muted-foreground">{props.label}</Text>
      <Text class="text-xs text-muted-foreground">{props.state}</Text>
    </View>
  );
}

export function UsageRows(props: { limits: PanelLimits }) {
  return (
    <If when={props.limits.notice} else={<Limits limits={props.limits} />}>
      {(notice) => <Notice label="Limits" state="Unavailable" text={notice()} />}
    </If>
  );
}

const allTokens = (used: ThreadUsed["tokens"]) => used.input + used.cacheRead + used.cacheWrite + used.output;
const price = (cost: number | null | undefined) => (cost == null ? "Unpriced" : dollars(cost));

function Line(props: { name: string; tokens: number; cost?: string }) {
  return (
    <View class="min-h-6 flex-row items-center gap-2" accessible accessibilityLabel={[props.name, `${figure(props.tokens)} tokens`, props.cost].filter(Boolean).join(", ")}>
      <Text class="min-w-0 flex-1 truncate text-xs text-muted-foreground">{props.name}</Text>
      <Text class="shrink-0 text-xs text-muted-foreground tabular-nums">{figure(props.tokens)}</Text>
      <If when={props.cost}>{(cost) => <Text class="w-16 shrink-0 text-right text-xs text-foreground tabular-nums">{cost()}</Text>}</If>
    </View>
  );
}

const SPENT = "spent";

/** What the chat and its subagents used since it began. */
function Spent(props: { chat: ChatRef }) {
  const used = followUsed(untracked(() => props.chat));
  const open = () => isToggled(SPENT);
  const all = () => figure(allTokens(used().tokens));
  const about = () => (used().partlyPriced ? "API estimate with subagents. It leaves out models without a known price." : "API estimate with subagents.");
  return (
    <If when={used().models.length > 0} else={<If when={used().needsAccess}><Notice label="Cost" state="Not counted" text="Allow usage access to count this agent's tokens." /></If>}>
      <View>
        <View
          class={cx("min-h-7 flex-row items-center gap-2 rounded-md px-2 hover:bg-accent", phone("min-h-12"), focusRing)}
          role="button"
          focusable
          accessible
          accessibilityLabel={`Cost of this chat. ${about()}`}
          accessibilityValue={{ text: `${price(used().cost)}, ${all()} tokens` }}
          accessibilityState={{ expanded: open() }}
          tooltip={tooltip(about(), undefined, "left")}
          onPress={() => toggleLimits(SPENT)}
        >
          <Text class="flex-1 text-xs text-muted-foreground">Cost</Text>
          <Text class="shrink-0 text-xs text-muted-foreground tabular-nums">{`${all()} tokens`}</Text>
          <Text class="shrink-0 text-xs font-medium text-foreground tabular-nums">{price(used().cost)}</Text>
          <Icon name={open() ? "chevron-down" : "chevron-right"} size="xs" />
        </View>
        <If when={open()}>
          <View class="px-2 pb-1">
            <If when={used().models.length > 1}>
              <Each of={used().models} key={(row) => row.key}>
                {(row) => <Line name={row().model} tokens={allTokens(row().tokens)} cost={price(row().cost)} />}
              </Each>
              <View class="my-1 h-px bg-border" />
            </If>
            <Line name="Input" tokens={used().tokens.input} />
            <Line name="Cache read" tokens={used().tokens.cacheRead} />
            <Line name="Cache write" tokens={used().tokens.cacheWrite} />
            <Line name="Output" tokens={used().tokens.output} />
          </View>
        </If>
      </View>
    </If>
  );
}

export const SpentRows = (props: { chat: ChatRef }) => <Each of={[props.chat]} key={chatKey}>{(chat) => <Spent chat={chat()} />}</Each>;

/** "840", "84k", "1.2M". */
function tokens(count: number) {
  if (count < 1000) return `${count}`;
  if (count < 1_000_000) return `${Math.round(count / 1000)}k`;
  return `${Math.round(count / 100_000) / 10}M`;
}

export function ContextRow(props: { context: PanelContext }) {
  const tone = (): Tone => {
    const percent = props.context.percent ?? 0;
    return percent >= 90 ? "error" : percent >= 80 ? "warning" : null;
  };
  const value = () => (props.context.max == null ? tokens(props.context.used) : `${tokens(props.context.used)} / ${tokens(props.context.max)}`);
  const details = () => {
    const { used, max, percent, input, cached, output } = props.context;
    return [
      percent == null ? `Context: ${tokens(used)} tokens used` : `Context: ${percent}% used`,
      max == null ? null : `${used.toLocaleString()} of ${max.toLocaleString()} tokens`,
      input == null ? null : cached ? `Input: ${input.toLocaleString()}, ${cached.toLocaleString()} cached` : `Input: ${input.toLocaleString()}`,
      output == null ? null : `Output: ${output.toLocaleString()}`,
    ].filter(Boolean).join("\n");
  };
  return (
    <View
      class={cx("min-h-7 flex-row items-center gap-3 rounded-md px-2 hover:bg-accent", phone("min-h-12"), focusRing)}
      focusable
      accessible
      accessibilityLabel={details().replaceAll("\n", ". ")}
      tooltip={tooltip(details(), undefined, "left")}
    >
      <Text class="text-xs text-muted-foreground">Context</Text>
      <View class={cx("h-0.75 min-w-12 flex-1 rounded-full bg-muted-foreground/24", props.context.percent == null && "opacity-0")}>
        <View class={cx("h-full rounded-full", tone() ? bars[tone()!] : "bg-muted-foreground")} style={{ width: `${props.context.percent ?? 0}%` }} />
      </View>
      <Text class={cx("shrink-0 text-xs font-medium tabular-nums", ink(tone()))}>{value()}</Text>
    </View>
  );
}
