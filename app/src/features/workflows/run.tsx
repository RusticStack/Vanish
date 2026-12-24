// One run: what it is about, its steps as they went, and what the picked one did.
import { computed, signal, Text, untracked, View, type JSX } from "nsh";
import { attempt, confirm, timeAgo } from "../../shell/api";
import { Button, EmptyState, ScrollArea } from "../../ui";
import { PauseCard, QuestionCard, StepCard } from "./card";
import { workflows, type WorkflowLink, type WorkflowReference, type WorkflowRunHead } from "./data";
import { Chip, PageLink, ReferenceChip, StateWord, TextButton } from "./parts";
import { Timeline } from "./timeline";
import { clock, duration, lasted } from "./words";

// From this width the picked step stands beside the steps.
const WIDE = 672;

export function Run(props: {
  server: string;
  run: string;
  /** Above the title: the way back, and what the run is looked at for. */
  context?: JSX.Element;
  /** Pages its question names. */
  links?: readonly WorkflowLink[];
  /** Its questions are answered elsewhere on the page. */
  decided?: boolean;
  /** Told how to get the first thing the run touched. */
  linked?: (first: () => WorkflowReference | null) => void;
  onOpenRun: (run: string, title?: string) => void;
}) {
  const server = untracked(() => props.server);
  const id = untracked(() => props.run);
  const story = workflows.story(server, id);
  const head = computed(() => story.state().head ?? null);
  untracked(() => props.linked)?.(() => head()?.references[0] ?? null);
  const now = clock(() => head() !== null && head()!.endedAt == null);
  const width = signal(0);
  const picked = signal<string | null>(null);
  const busy = signal(false);

  // A picked line can be gone after the next read: quick steps are folded anew.
  const kept = computed(() => {
    const key = picked();
    return key !== null && story.lines.find(key) !== undefined ? key : null;
  });
  const current = () => kept() ?? head()?.shown ?? null;
  const card = computed(() => {
    const key = current();
    story.state().reads;
    if (key === null) return null;
    story.lines.find(key);
    return story.card(key);
  });
  /** The pause stands above the step it happened at. */
  const pause = () => {
    const paused = head()?.pause;
    return paused && (current() === "pause" || current() === `step:${paused.step}`) ? paused : null;
  };
  const pick = (key: string) => {
    const line = untracked(() => story.lines.find(key));
    // A question is answered above, not beside.
    picked.set(line && line.endedAt == null && head()?.questions.some((question) => question.name === line.name) ? null : key);
  };

  const act = async (failure: string, command: () => Promise<void>) => {
    if (busy()) return;
    busy.set(true);
    await attempt(failure, command());
    busy.set(false);
  };
  const stop = async () => {
    const sure = await confirm({
      title: `Cancel ${head()?.title ?? "this run"}?`,
      description: "Its agents stop and the run cannot be resumed.",
      confirmLabel: "Cancel run",
      destructive: true,
    });
    if (sure) await act("Could not cancel the run", () => workflows.cancel(server, id));
  };

  const Top = (top: { head: WorkflowRunHead }) => (
    <View class="shrink-0 gap-1">
      {props.context}
      <If when={top.head.parent}>
        {(parent) => <TextButton label={`Part of ${top.head.parentTitle ?? "another run"}`} onPress={() => props.onOpenRun(parent(), top.head.parentTitle ?? undefined)} />}
      </If>
      <View class="flex-row items-center gap-2">
        <Text class="min-w-0 flex-1 text-base font-semibold text-foreground" role="header">
          {top.head.title}
        </Text>
        <StateWord word={top.head.word} tone={top.head.tone} />
        <If when={top.head.endedAt == null}>
          <Button size="xs" variant="ghost-destructive" icon="square" label="Stop" hint="Cancel run" disabled={busy()} onPress={() => void stop()} />
        </If>
      </View>
      <View class="flex-row flex-wrap items-center gap-1.5">
        <Chip workflow={top.head.workflow} />
        <Text class="text-xs text-muted-foreground">
          {[
            top.head.workflow,
            `started ${timeAgo(top.head.startedAt, now())}`,
            top.head.pause ? null : `${top.head.endedAt == null ? "" : "took "}${duration(lasted(top.head.startedAt, top.head.endedAt, now()))}${top.head.endedAt == null ? " so far" : ""}`,
            top.head.retired ? "its version is no longer registered" : null,
          ]
            .filter(Boolean)
            .join(" · ")}
        </Text>
      </View>
      <If when={top.head.references.length > 0 || (props.links?.length ?? 0) > 0}>
        <View class="flex-row flex-wrap items-center gap-1.5 pt-1.5" role="group" accessibilityLabel="What the run touched">
          <Each of={top.head.references} key={(reference) => reference.key}>
            {(reference) => <ReferenceChip server={server} reference={reference()} small={reference().title !== "" && top.head.title.includes(reference().title)} />}
          </Each>
          <Each of={props.links ?? []} key={(link) => link.url}>
            {(link) => <PageLink server={props.server} link={link()} />}
          </Each>
        </View>
      </If>
      <If when={story.state().error}>{(error) => <Text class="pt-1 text-xs text-destructive-foreground">{error()}</Text>}</If>
    </View>
  );

  const Questions = () => (
    <Each of={props.decided ? [] : (head()?.questions ?? [])} key={(question) => question.key}>
      {(question) => <QuestionCard server={server} question={question()} now={now()} />}
    </Each>
  );

  const What = () => (
    <View class="min-w-0 gap-3" role="region" accessibilityLabel="What happened" selectable>
      <If when={pause()}>
        {(paused) => (
          <PauseCard pause={paused()} retired={head()?.retired ?? false} now={now()} busy={busy()} onResume={() => void act("Could not resume the run", () => workflows.resume(server, id))} />
        )}
      </If>
      <Each of={card() && card()!.kind !== "pause" ? [card()!] : []} key={(shown) => shown.key}>
        {(shown) => <StepCard server={server} card={shown()} told={pause()?.reason} now={now()} onOpenRun={props.onOpenRun} />}
      </Each>
      <If when={!pause() && !card() && head()?.questions.length === 0}>
        <Text class="text-xs text-muted-foreground">Nothing yet.</Text>
      </If>
    </View>
  );

  const Steps = (steps: { flat: boolean; class?: string }) => (
    <Timeline server={server} story={story} now={now()} ended={head()?.endedAt != null} picked={kept()} current={current()} flat={steps.flat} class={steps.class} onPick={pick} />
  );

  return (
    <View class="min-h-0 min-w-0 flex-1" role="region" accessibilityLabel="The run" onLayout={(event) => width.set(event.bounds.size.width)}>
      <If
        when={head()}
        else={
          <If
            when={story.state().error}
            else={
              <View class="p-5">
                {props.context}
                <Text class="text-xs text-muted-foreground">Loading steps…</Text>
              </View>
            }
          >
            {(error) => <EmptyState icon="workflow" title="This run is not here" description={error()} />}
          </If>
        }
      >
        {(top) => (
          <If
            when={width() >= WIDE}
            else={
              <ScrollArea contentClass="gap-4 px-5 pb-10 pt-4">
                <Top head={top()} />
                <Questions />
                <Steps flat />
                <View class="border-t border-border pt-4">
                  <What />
                </View>
              </ScrollArea>
            }
          >
            <View class="min-h-0 flex-1">
              <View class="shrink-0 px-5 pb-3 pt-4">
                <Top head={top()} />
              </View>
              <View class="min-h-0 flex-1 flex-row border-t border-border">
                <Steps flat={false} class="h-full w-2/5 min-w-84 shrink-0" />
                <ScrollArea class="h-full min-w-0 flex-1 border-l border-border" contentClass="gap-4 px-6 pb-10 pt-5">
                  <Questions />
                  <What />
                </ScrollArea>
              </View>
            </View>
          </If>
        )}
      </If>
    </View>
  );
}
