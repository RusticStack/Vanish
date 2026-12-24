// What stands before the first row and after the last one.
import { Text, View } from "nsh";
import { findThread, setting } from "../../shell/api";
import { cx, focusRing } from "../../ui";
import { openChat } from "./links";
import { Now } from "./now";
import { LineIcon } from "./parts";
import type { ChatView } from "./view";
import { widths } from "./widths";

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

/** Whose subagent this is; opens that chat. */
function Parent(props: { view: ChatView; thread: string }) {
  const title = () => (props.view.chat && findThread({ server: props.view.chat.server, thread: props.thread })?.title) ?? "Parent thread";
  return (
    <View
      role="button"
      class={cx("group mb-2 min-h-8 w-full select-none flex-row items-center gap-1.5 rounded-md px-0.5 py-1", focusRing)}
      accessibilityLabel={`Subagent of ${title()}. Open parent thread`}
      onPress={() => openChat(props.view, { thread: props.thread, title: title() }, false)}
    >
      <LineIcon name="bot" />
      <Text class="shrink-0 text-sm text-muted-foreground group-hover:text-foreground">Subagent of</Text>
      <Text class="min-w-0 shrink truncate text-sm text-muted-foreground opacity-70 group-hover:text-foreground">{title()}</Text>
    </View>
  );
}

export function Head(props: { view: ChatView }) {
  return (
    <View class={cx("mx-auto w-full pt-6", widths[setting("chatWidth")])}>
      <If when={props.view.state().hasEarlier || props.view.state().earlierError}><EarlierButton view={props.view} /></If>
      <If when={props.view.state().parent}>{(parent) => <Parent view={props.view} thread={parent()} />}</If>
    </View>
  );
}

export function Foot(props: { view: ChatView }) {
  return (
    <View class={cx("mx-auto w-full pb-4", widths[setting("chatWidth")])}>
      <Now view={props.view} />
    </View>
  );
}
