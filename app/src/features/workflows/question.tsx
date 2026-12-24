// A question that waits for a person: what it is about, what the run did, and the choices.
import { computed, signal, Text, untracked, View, type InputRef, type JSX } from "nsh";
import { Button as Press } from "nsh/base";
import { timeAgo } from "../../shell/api";
import { cx, focusKeys, focusRing, Icon, Input, Kbd, onPhone, ScrollArea, Spinner } from "../../ui";
import { workflows, type WorkflowQuestion, type WorkflowReference } from "./data";
import { Markdown } from "./markdown";
import { KeyButton, PageLink, ReferenceChip } from "./parts";
import { reasons, refusals, sending } from "./state";
import { clock } from "./words";

/** What a choice was picked with a number, and the question it belongs to. */
export interface Armed {
  key: string;
  choice: string;
}

export function Decision(props: {
  server: string;
  question: WorkflowQuestion;
  answered: string | null;
  armed: string | null;
  /** The run lies over the question: `children`. */
  runOpen: boolean;
  children?: JSX.Element;
  back?: JSX.Element;
  linked: (first: () => WorkflowReference | null) => void;
  reasonRef: (field: InputRef) => void;
  onArm: (choice: string | null) => void;
  onChoose: (choice: string) => void;
  onOpenRun: () => void;
  /** Leaves the reason for the keys of the list. */
  onLeave: () => void;
}) {
  const server = untracked(() => props.server);
  const { key, runId } = untracked(() => props.question);
  const now = clock(() => false);
  const story = workflows.story(server, runId);
  const head = () => story.state().head ?? null;
  untracked(() => props.linked)(() => head()?.references[0] ?? null);
  const evidence = computed(() => {
    story.state().reads;
    return story.evidence();
  });
  const typing = signal(false);
  const reason = () => reasons.of(key) ?? "";
  const pending = () => sending.of(key);
  const chosen = () => props.question.choices.find((choice) => choice.value === props.armed) ?? null;
  const lacking = () => Boolean(chosen()?.needsReason) && reason().trim() === "";
  const keys = focusKeys({
    "mod+enter": () => {
      if (chosen()) props.onChoose(chosen()!.value);
    },
    escape: props.onLeave,
  });

  return (
    <View class="min-h-0 min-w-0 flex-1">
      <If when={!props.runOpen} else={props.children}>
        <View class="min-h-0 flex-1">
          <View class="shrink-0 flex-row items-start gap-2 border-b border-border px-4 py-2.5">
            {props.back}
            <View class="min-w-0 flex-1">
              <Text class="text-sm font-semibold text-foreground" role="header">
                {head()?.title ?? props.question.title}
              </Text>
              <View class="mt-0.5 flex-row flex-wrap items-center gap-2">
                <Text class="text-xs font-medium text-foreground/80">{props.question.kind}</Text>
                <Text class="text-xs text-muted-foreground">{head()?.workflow ?? ""}</Text>
                <Text class="text-xs text-muted-foreground">asked {timeAgo(props.question.askedAt, now())}</Text>
              </View>
              <If when={(head()?.references.length ?? 0) + props.question.links.length > 0}>
                <View class="mt-1.5 flex-row flex-wrap items-center gap-1.5" role="group" accessibilityLabel="Linked items">
                  <Each of={head()?.references ?? []} key={(reference) => reference.key}>
                    {(reference, index) => (
                      <View class="flex-row items-center gap-1">
                        <ReferenceChip server={server} reference={reference()} />
                        <If when={index() === 0}>
                          <Kbd label="L" />
                        </If>
                      </View>
                    )}
                  </Each>
                  <Each of={props.question.links} key={(link) => link.url}>
                    {(link) => <PageLink server={props.server} link={link()} />}
                  </Each>
                </View>
              </If>
            </View>
            <KeyButton icon="panels-top-left" label="Open run" cap="O" onPress={props.onOpenRun} />
          </View>
          <ScrollArea contentClass="px-4 py-3">
            <View class="max-w-[620px]" selectable>
              <Text class="text-sm font-medium text-foreground">
                {props.question.title}
              </Text>
              <If when={props.question.body}>{(body) => <Markdown text={body()} server={props.server} class="mt-1.5" />}</If>
              <If when={evidence().length > 0}>
                <View class="mt-4 gap-1 border-t border-border pt-3">
                  <Text class="pb-0.5 text-xs font-medium text-muted-foreground" role="header">
                    What the run did
                  </Text>
                  <Each of={evidence()} key={(step) => step.name}>
                    {(step) => (
                      <View class="flex-row gap-2">
                        <Text class={cx("w-24 shrink-0 truncate text-xs font-medium", step().failed ? "text-destructive-foreground" : "text-foreground")}>{step().name}</Text>
                        <Text class="min-w-0 flex-1 truncate text-xs text-muted-foreground">{step().text}</Text>
                      </View>
                    )}
                  </Each>
                </View>
              </If>
            </View>
          </ScrollArea>
        </View>
      </If>
      <View class="shrink-0 border-t border-border bg-card px-4 py-3" role="group" accessibilityLabel="Your answer">
        <If
          when={props.question.open && props.answered === null}
          else={
            <View class="flex-row items-center gap-2">
              <If when={props.answered} else={<Text class="text-sm text-muted-foreground">This question was closed somewhere else, so nothing here can answer it.{onPhone() ? "" : " Press J for the next one."}</Text>}>
                {(choice) => (
                  <>
                    <Icon name="check" tone="success" />
                    <Text class="min-w-0 flex-1 text-sm text-foreground">Answered {choice()}. The run goes on without you.</Text>
                  </>
                )}
              </If>
            </View>
          }
        >
          <View class="flex-row flex-wrap gap-2">
            <Each of={props.question.choices} key={(choice) => choice.value}>
              {(choice, index) => (
                <Press
                  class={cx(
                    "min-w-44 flex-1 items-stretch gap-0.5 rounded-lg border px-2.5 py-2 disabled:opacity-64",
                    focusRing,
                    choice().value === props.armed ? "border-primary bg-primary/8" : "border-border hover:border-foreground/25 hover:bg-accent/50",
                  )}
                  selected={choice().value === props.armed}
                  disabled={pending() !== null}
                  accessibilityLabel={choice().description ? `${choice().value}. ${choice().description}` : choice().value}
                  onPress={() => props.onChoose(choice().value)}
                >
                  <View class="flex-row items-center gap-2">
                    <Kbd label={String(index() + 1)} variant="outline" />
                    <Text class="min-w-0 flex-1 truncate text-sm font-medium text-foreground">{choice().value}</Text>
                    <If when={pending() === choice().value}>
                      <Spinner size="sm" />
                    </If>
                  </View>
                  <If when={choice().description}>{(text) => <Text class="line-clamp-2 text-xs text-muted-foreground">{text()}</Text>}</If>
                </Press>
              )}
            </Each>
          </View>
          <View {...keys} onFocusIn={() => (typing.set(true), keys.onFocusIn())} onFocusOut={() => (typing.set(false), keys.onFocusOut())}>
            <Input
              ref={props.reasonRef}
              multiline
              size="sm"
              class="mt-2"
              value={reason()}
              disabled={pending() !== null}
              accessibilityLabel={`Reason for ${props.question.title}`}
              placeholder={onPhone() ? "Reason. Goes with whichever answer you pick." : "Reason (r). Goes with whichever answer you pick."}
              onChange={(text) => reasons.set(key, text || null)}
            />
          </View>
          <View class="mt-2 min-h-6 flex-row items-center gap-2" accessibilityLiveRegion="polite">
            <If when={pending()}>{(choice) => <Text class="text-xs text-muted-foreground">Sending {choice()}…</Text>}</If>
            <If when={pending() === null ? refusals.of(key) : null}>
              {(why) => <Text class="min-w-0 flex-1 text-xs text-destructive-foreground">Not answered: {why()} Nothing changed; try again.</Text>}
            </If>
            <If when={pending() === null && !refusals.of(key) ? chosen() : null}>
              {(choice) => (
                <>
                  <Text class="text-xs text-foreground">{onPhone()
                      ? lacking() ? `${choice().value} needs a reason. Write it, then tap ${choice().value} again.` : `Tap ${choice().value} to answer.`
                      : lacking() ? `${choice().value} needs a reason. Write it, then press` : `Answer ${choice().value}? Press`}</Text>
                  <Kbd keys={lacking() || typing() ? "mod+enter" : "enter"} />
                  <KeyButton label="Cancel" cap="Esc" onPress={() => props.onArm(null)} />
                </>
              )}
            </If>
            <If when={pending() === null && !refusals.of(key) && !chosen()}>
              <Text class="text-xs text-muted-foreground">
                {onPhone() ? "Tap a choice to answer." : typing() ? "Click a choice, or press Esc and pick with a number." : "Pick with a number, then confirm with Enter, or click a choice."}
              </Text>
            </If>
          </View>
        </If>
      </View>
    </View>
  );
}
