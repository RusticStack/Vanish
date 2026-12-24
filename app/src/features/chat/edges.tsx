// What stands before the first row and after the last one.
import { computed, Text, View } from "nsh";
import type { ChatOrigin } from "vanish-native";
import { openSurface, setting } from "../../shell/api";
import { nextModel } from "../../shell/next-model";
import { cx, focusRing, phone, type IconName } from "../../ui";
import { openChat, serverLabel } from "./links";
import { Now } from "./now";
import { LineIcon } from "./parts";
import type { ChatView } from "./view";
import { widths } from "./widths";
import { Handoff } from "./work";

function EarlierButton(props: { view: ChatView }) {
  const state = () => props.view.state();
  return (
    <View class="w-full gap-1.5 pb-2">
      <View
        role="button"
        class={cx("group select-none flex-row items-center gap-3 rounded-md py-1.5", focusRing)}
        accessibilityLabel={state().loadingEarlier ? "Loading earlier turns" : "Load earlier turns"}
        disabled={state().loadingEarlier}
        onPress={() => props.view.feed.loadEarlier()}
      >
        <View class="h-px flex-1 bg-border" />
        <Text class="text-xs text-muted-foreground group-hover:text-foreground">{state().loadingEarlier ? "Loading earlier turns…" : "Load earlier turns"}</Text>
        <View class="h-px flex-1 bg-border" />
      </View>
      <If when={state().earlierError}>
        {(earlierError) => (
          <Text class="text-center text-xs text-muted-foreground" role="status">
            {earlierError()}
          </Text>
        )}
      </If>
    </View>
  );
}

const origins: Record<ChatOrigin["kind"], { icon: IconName; label: string; nameless: string }> = {
  subagent: { icon: "bot", label: "Subagent of", nameless: "Parent thread" },
  side: { icon: "messages-square", label: "Context from", nameless: "Parent thread" },
  workflow: { icon: "workflow", label: "Step of the workflow run", nameless: "Workflow run" },
};

/** What this chat came from; opens it. */
function Origin(props: { view: ChatView; origin: ChatOrigin }) {
  const look = () => origins[props.origin.kind];
  const name = () => props.origin.title ?? look().nameless;
  const title = () => (props.origin.server ? `${name()} on ${serverLabel(props.origin.server)}` : name());
  // Beside the chat it came from, a side chat has no need to lead there.
  const leads = () => !(props.view.embedded && props.origin.kind === "side");
  const open = () => {
    if (props.origin.kind === "workflow") openSurface("workflow-run", { resource: props.origin.id, title: name() });
    else openChat(props.view, { thread: props.origin.id, server: props.origin.server, title: name() }, false);
  };
  return (
    <View
      role={leads() ? "button" : undefined}
      class={cx("group mb-2 min-h-8 w-full select-none flex-row items-center gap-1.5 rounded-md px-0.5 py-1", phone("min-h-12"), leads() && focusRing)}
      accessibilityLabel={`${look().label} ${title()}`}
      onPress={leads() ? open : undefined}
    >
      <LineIcon name={look().icon} />
      <Text class={cx("shrink-0 text-sm text-muted-foreground", leads() && "group-hover:text-foreground")}>{look().label}</Text>
      <Text class={cx("min-w-0 shrink truncate text-sm text-muted-foreground opacity-70", leads() && "group-hover:text-foreground")}>{title()}</Text>
    </View>
  );
}

export function Head(props: { view: ChatView }) {
  return (
    <View class={cx("mx-auto w-full pt-6", widths[setting("chatWidth")])}>
      <If when={props.view.state().hasEarlier || props.view.state().earlierError}><EarlierButton view={props.view} /></If>
      <If when={props.view.state().origin}>{(origin) => <Origin view={props.view} origin={origin()} />}</If>
    </View>
  );
}

/** The next message goes to another model, which gets the conversation told. */
function PendingHandoff(props: { view: ChatView }) {
  const handoff = computed(() => {
    const { chat, feed, state } = props.view;
    const next = chat && nextModel(chat);
    // Asked again when a turn starts or ends.
    state();
    return next ? feed.handoffTo(next.instance, next.model) : null;
  }, { equals: (a, b) => JSON.stringify(a) === JSON.stringify(b) });
  return (
    <If when={handoff()}>
      {(handoff) => (
        <View class="min-h-6 w-full select-none flex-row items-start gap-1.5 px-0.5 py-1" role="status">
          <LineIcon name="arrow-right-left" />
          <Text class="shrink-0 text-sm leading-relaxed text-muted-foreground">Context handoff pending</Text>
          <Handoff handoff={handoff()} />
        </View>
      )}
    </If>
  );
}

export function Foot(props: { view: ChatView }) {
  return (
    <View class={cx("mx-auto w-full pb-4", widths[setting("chatWidth")])}>
      <PendingHandoff view={props.view} />
      <Now view={props.view} />
    </View>
  );
}
