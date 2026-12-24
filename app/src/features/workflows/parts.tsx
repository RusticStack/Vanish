// Small pieces the lists, questions and runs share.
import { Text, View, type JSX } from "nsh";
import { Button as Press } from "nsh/base";
import type { WorkflowFact, WorkflowLink, WorkflowReference, WorkflowReferenceMark, WorkflowTone } from "vanish-native";
import { Button, cx, focusRing, Icon, type IconName, type IconTone, Kbd, onPhone, phone } from "../../ui";
import { canOpen, openReference, openWeb } from "./open";
import { chip } from "./words";

const chipColors = [
  ["bg-sky-500/15", "text-sky-300"],
  ["bg-violet-500/15", "text-violet-300"],
  ["bg-amber-500/15", "text-amber-300"],
  ["bg-emerald-500/15", "text-emerald-300"],
  ["bg-rose-500/15", "text-rose-300"],
] as const;

/** Which workflow a run is of, at a glance. */
export function Chip(props: { workflow: string }) {
  const look = () => chip(props.workflow, chipColors.length);
  return (
    <View class={cx("size-4 shrink-0 items-center justify-center rounded-sm", chipColors[look().color]![0])} accessibilityElementsHidden>
      <Text class={cx("text-[8px] font-bold leading-none", chipColors[look().color]![1])}>{look().letters}</Text>
    </View>
  );
}

const stateText: Record<WorkflowTone, string> = {
  input: "text-warning-foreground",
  failed: "text-destructive-foreground",
  working: "text-info-foreground",
  quiet: "text-muted-foreground",
  done: "text-success-foreground",
};

/** The state of a run. */
export function StateWord(props: { word: string; tone: WorkflowTone }) {
  return (
    <View class="shrink-0 flex-row items-center gap-1">
      <If when={props.tone === "working"}>
        <View class="size-1.5 rounded-full bg-info" />
      </If>
      <If when={props.tone === "done"}>
        <Icon name="check" size="xs" tone="success" />
      </If>
      <Text class={cx("text-xs font-medium", stateText[props.tone])}>{props.word}</Text>
    </View>
  );
}

const marks: Record<WorkflowReferenceMark, [IconName, IconTone]> = {
  link: ["link", "muted"],
  thread: ["message-square", "muted"],
  issue: ["circle-dot", "success"],
  issueClosed: ["circle-check", "muted"],
  pullRequest: ["git-pull-request", "success"],
  pullRequestMerged: ["git-merge", "muted"],
  pullRequestClosed: ["git-pull-request-closed", "destructive"],
};

/** A thing the run touched: opens it. */
export function ReferenceChip(props: { server: string; reference: WorkflowReference; small?: boolean }) {
  const title = () => (props.small ? "" : props.reference.title);
  return (
    <Press
      class={cx("min-w-0 max-w-72 flex-row items-center gap-1.5 rounded-full border border-border bg-card", focusRing, props.small ? "min-h-5 px-1.5" : cx("min-h-6 px-2", phone("min-h-9 px-3")), canOpen(props.reference) && "hover:bg-accent")}
      hitSlop={onPhone() ? (props.small ? 12 : 4) : undefined}
      disabled={!canOpen(props.reference)}
      accessibilityLabel={props.reference.title ? `${props.reference.label} ${props.reference.title}` : props.reference.label}
      onPress={() => openReference(props.server, props.reference)}
    >
      <Icon name={marks[props.reference.mark][0]} tone={marks[props.reference.mark][1]} size="xs" />
      <Text class="shrink-0 text-xs text-muted-foreground">{props.reference.label}</Text>
      <If when={title()}>
        <Text class="min-w-0 shrink truncate text-xs text-foreground">{title()}</Text>
      </If>
    </Press>
  );
}

/** A page a question names: opens it in the browser. */
export function PageLink(props: { server: string; link: WorkflowLink }) {
  return (
    <Press
      class={cx("min-h-6 flex-row items-center gap-1 rounded-sm px-1 text-muted-foreground hover:text-foreground", phone("min-h-12"), focusRing)}
      accessibilityLabel={`Open ${props.link.label}`}
      onPress={() => void openWeb(props.link.url, props.server)}
    >
      <Text class="text-xs">{props.link.label}</Text>
      <Icon name="external-link" size="xs" />
    </Press>
  );
}

/** A word that can be pressed, underlined, in or after a text. */
export function TextButton(props: { label: string; accessibilityLabel?: string; disabled?: boolean; plain?: boolean; onPress: () => void }) {
  return (
    <Press
      class={cx("self-start rounded-sm text-muted-foreground hover:text-foreground disabled:opacity-64", focusRing)}
      disabled={props.disabled}
      accessibilityLabel={props.accessibilityLabel ?? props.label}
      onPress={props.onPress}
    >
      <Text class={cx("text-xs", !props.plain && "underline")}>{props.label}</Text>
    </Press>
  );
}

/** A part of the way to what is shown: leads back there unless it is shown. */
export function TextCrumb(props: { label: string; current: boolean; onPress: () => void }) {
  return (
    <If
      when={!props.current}
      else={
        <Text class="shrink-0 text-sm font-semibold text-foreground" role="header">
          {props.label}
        </Text>
      }
    >
      <Press class={cx("shrink-0 rounded-sm text-muted-foreground hover:text-foreground", focusRing)} accessibilityLabel={props.label} onPress={props.onPress}>
        <Text class="text-sm">{props.label}</Text>
      </Press>
    </If>
  );
}

/** What a step left behind: names and values, or only values. */
export function Facts(props: { facts: readonly WorkflowFact[] }) {
  const named = () => props.facts.some((fact) => fact.label);
  return (
    <If when={props.facts.length > 0}>
      <View class={named() ? "mt-3 gap-1.5" : "mt-3 gap-1"}>
        <Each of={props.facts} key={(fact) => `${fact.label}\n${fact.value}`}>
          {(fact) => (
            <View class="flex-row gap-4">
              <If when={named()}>
                <Text class="w-28 shrink-0 truncate text-sm text-muted-foreground">{fact().label ?? ""}</Text>
              </If>
              <Text class="min-w-0 flex-1 text-sm text-foreground">
                {fact().value}
              </Text>
            </View>
          )}
        </Each>
      </View>
    </If>
  );
}

/** A button that says its key. */
export function KeyButton(props: { label: string; cap: string; icon?: IconName; onPress: () => void }) {
  return (
    <Button size="xs" variant="ghost" icon={props.icon} accessibilityLabel={props.label} onPress={props.onPress}>
      <Text class="text-xs font-medium">{props.label}</Text>
      <Kbd label={props.cap} />
    </Button>
  );
}

/** A key and what it does. */
export function Hint(props: { keys: readonly string[]; children: JSX.Element }) {
  return (
    <View class="flex-row items-center gap-1">
      <Each of={props.keys} key={(key) => key}>
        {(key) => <Kbd label={key()} />}
      </Each>
      <Text class="text-xs text-muted-foreground">{props.children}</Text>
    </View>
  );
}

/** A line across the page about something wrong. */
export function Notice(props: { title: string; text?: string; children?: JSX.Element }) {
  return (
    <View class="shrink-0 flex-row items-center gap-3 border-b border-border bg-destructive/4 px-4 py-2" role="alert">
      <Text class="min-w-0 flex-1 text-xs text-muted-foreground">
        <Text class="font-medium text-destructive-foreground">{props.title}</Text>
        {props.text ? ` ${props.text}` : ""}
      </Text>
      {props.children}
    </View>
  );
}
