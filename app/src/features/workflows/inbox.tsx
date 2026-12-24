// Workflows as one workspace: a dense list to scan and filter, and the picked row beside it. A row
// with an open question is decided right there; one without shows its run.
import { cleanup, computed, effect, keymap, signal, Text, untracked, View, windowSize, type InputRef, type ListRef } from "nsh";
import { BackHandler } from "nsh/mobile";
import { timeAgo } from "../../shell/api";
import { Button, Icon, onPhone } from "../../ui";
import type { RunList, WorkflowQuestion, WorkflowReference } from "./data";
import { everything, ListPane, type Narrowed } from "./list";
import { openReference, openWeb } from "./open";
import { Hint, KeyButton } from "./parts";
import { Decision, type Armed } from "./question";
import { Run } from "./run";
import { reasons, runOpen, scope, send, shown } from "./state";
import { clock } from "./words";

// Narrower than this, the list and the detail take turns.
const WIDE = 840;

interface Detail {
  /** Its row, when the list has one. */
  key: string | null;
  run: string;
  question: WorkflowQuestion | null;
}

function QueueClear(props: { answered: number; hidden: number; onShowAll: () => void }) {
  return (
    <View class="flex-1 items-center justify-center gap-2 p-6">
      <Icon name="check" size="xl" tone="success" />
      <Text class="text-sm font-medium text-foreground">{props.answered === 0 ? "Nothing here waits on you." : "Queue clear."}</Text>
      <Text class="text-center text-xs text-muted-foreground">
        {[
          props.answered > 0 ? `${props.answered} answered in this session.` : null,
          props.hidden > 0 ? `${props.hidden} more ${props.hidden === 1 ? "waits" : "wait"} outside this filter.` : null,
        ]
          .filter(Boolean)
          .join(" ")}
      </Text>
      <If when={props.hidden > 0}>
        <Button size="sm" variant="outline" label="Show all" onPress={props.onShowAll} />
      </If>
    </View>
  );
}

export function Inbox(props: { server: string; list: RunList }) {
  const server = untracked(() => props.server);
  const list = untracked(() => props.list);
  const { rows, facts } = list;
  const narrowed = signal<Narrowed>(everything);
  const all = () => scope() === "all";
  effect(() => list.show({ ...narrowed(), allRuns: all() }));

  /** The rows the keys stop at: what was answered here is passed over. */
  const stops = (key: string) => rows.find(key)?.answered == null;
  /** The row that stands for what is shown: the same question, else the same run. */
  const listed = computed(() => {
    const at = shown();
    if (!at) return null;
    const keys = new Set(rows.keys());
    return [at.key, at.question, `run:${at.run}`].find((key) => key !== null && keys.has(key)) ?? null;
  });
  const question = (key: string): WorkflowQuestion | null => {
    // Read again whenever the list says something changed.
    facts();
    rows.keys();
    return list.question(key);
  };
  /** What the detail shows, or nothing. */
  const detail = computed<Detail | null>((before) => {
    const at = shown();
    const row = listed();
    // A question closed somewhere else stays readable until something else is picked.
    if (at?.question && !row && before?.question?.key === at.question && question(at.question) === null) return { ...before, question: { ...before.question, open: false } };
    if (at && !row && at.key === null) return { key: null, run: at.run, question: null };
    const key = row ?? rows.keys().find(stops) ?? null;
    if (key === null) return null;
    const line = rows.find(key);
    if (!line) return null;
    const asked = line.question ?? (line.answered != null ? key : null);
    return { key, run: line.runId, question: asked === null ? null : question(asked) };
  });
  const answered = () => {
    const key = detail()?.key;
    return key ? (rows.find(key)?.answered ?? null) : null;
  };

  const armed = signal<Armed | null>(null);
  const armedChoice = () => (armed()?.key === detail()?.question?.key ? (armed()?.choice ?? null) : null);
  const reading = signal(false);
  /** The first thing the shown run touched. */
  const linked = signal<() => WorkflowReference | null>(() => null);
  const link = (first: () => WorkflowReference | null) => linked.set(first);
  let listView: ListRef | undefined;
  let filter: InputRef | undefined;
  let reason: InputRef | undefined;

  const pick = (key: string) => {
    const row = rows.find(key);
    if (!row) return;
    armed.set(null);
    shown.set({ key, run: row.runId, question: row.question ?? (row.answered != null ? key : null) });
  };
  const show = (key: string) => {
    pick(key);
    const at = rows.keys().indexOf(key);
    if (at >= 0) listView?.scrollToIndex({ index: at, viewPosition: 0.5, animated: false });
  };
  const next = (from: string | null, step: 1 | -1, around: boolean) => {
    const keys = rows.keys();
    const at = from === null ? -1 : keys.indexOf(from);
    for (let i = 1; i <= keys.length; i++) {
      const to = at < 0 ? (step > 0 ? i - 1 : keys.length - i) : at + step * i;
      if (!around && (to < 0 || to >= keys.length)) return null;
      const key = keys[(to + keys.length) % keys.length]!;
      if (key !== from && (all() || stops(key))) return key;
    }
    return null;
  };
  const move = (step: 1 | -1) =>
    untracked(() => {
      const key = next(detail()?.key ?? null, step, false);
      if (key) show(key);
    });

  const choose = (choice: string) =>
    untracked(async () => {
      const asked = detail()?.question;
      if (!asked?.open || answered() !== null) return;
      const needs = asked.choices.find((entry) => entry.value === choice)?.needsReason;
      if (needs && !reasons.of(asked.key)?.trim()) {
        armed.set({ key: asked.key, choice });
        reason?.focus();
        return;
      }
      armed.set(null);
      const picked = untracked(shown);
      const failure = await send(server, asked, choice);
      // What waits is worked through one after the other; a run is stayed with.
      if (failure !== null || untracked(all) || untracked(shown) !== picked) return;
      const after = untracked(() => next(asked.key, 1, true));
      if (after) show(after);
      else shown.set(null);
      runOpen.set(false);
    });
  const arm = (at: number) =>
    untracked(() => {
      const asked = detail()?.question;
      const choice = asked?.choices[at];
      if (!asked?.open || !choice || answered() !== null) return;
      armed.set({ key: asked.key, choice: choice.value });
      if (choice.needsReason && !reasons.of(asked.key)?.trim()) reason?.focus();
    });
  const openLinked = () =>
    untracked(() => {
      const at = detail();
      if (!at) return;
      const reference = linked()();
      if (reference) openReference(server, reference);
      else if (at.question?.links[0]) void openWeb(at.question.links[0].url, server);
    });
  const toggleRun = () =>
    untracked(() => {
      if (!detail()?.question) reading.set(true);
      else runOpen.set(!runOpen());
    });
  const back = () =>
    untracked(() => {
      if (armedChoice() !== null) armed.set(null);
      else if (runOpen()) runOpen.set(false);
      else reading.set(false);
    });

  effect(() => {
    if (onPhone() && reading()) cleanup(BackHandler.on("press", () => (back(), true)));
  });
  keymap.bind({ j: () => move(1), k: () => move(-1), down: () => move(1), up: () => move(-1) }, { repeat: true, when: "notEditing" });
  keymap.bind(
    {
      ...Object.fromEntries(Array.from({ length: 9 }, (_, at) => [String(at + 1), () => arm(at)])),
      "/": () => filter?.focus(),
      escape: back,
      l: openLinked,
      o: toggleRun,
      r: () => reason?.focus(),
    },
    { when: "notEditing" },
  );
  // A row that was clicked has the keyboard, and Enter would only press it again.
  keymap.bind("enter", () => armedChoice() !== null && void choose(armedChoice()!), { when: "notEditing", overFocused: "pointer" });

  const width = signal(windowSize().width);
  const wide = () => width() >= WIDE;
  const openRun = (run: string) => {
    armed.set(null);
    runOpen.set(false);
    shown.set({ key: null, run, question: null });
  };
  const Back = () => (
    <If when={!wide()}>
      <Button size="icon-sm" variant="ghost" icon="arrow-left" accessibilityLabel="Back to the list" onPress={() => reading.set(false)} />
    </If>
  );
  const now = clock(() => false);
  const Asked = (asked: { question: WorkflowQuestion; run: string }) => (
    <Decision
      server={server}
      question={asked.question}
      answered={answered()}
      armed={armedChoice()}
      back={<Back />}
      runOpen={runOpen()}
      linked={link}
      reasonRef={(field) => (reason = field)}
      onArm={(choice) => armed.set(choice === null ? null : { key: asked.question.key, choice })}
      onChoose={(choice) => void choose(choice)}
      onOpenRun={() => runOpen.set(true)}
      onLeave={() => reason?.blur()}
    >
      <Run
        server={server}
        run={asked.run}
        decided
        links={asked.question.links}
        context={
          <View class="mb-2 items-start gap-0.5">
            <KeyButton icon="arrow-left" label="Back to decision" cap="Esc" onPress={() => runOpen.set(false)} />
            <View class="flex-row items-center gap-1.5">
              <Text class="text-xs font-medium text-warning-foreground">{asked.question.kind}</Text>
              <Text class="min-w-0 shrink truncate text-xs text-foreground/80">{asked.question.title}</Text>
              <Text class="text-xs text-muted-foreground">· asked {timeAgo(asked.question.askedAt, now())}</Text>
            </View>
          </View>
        }
        onOpenRun={openRun}
      />
    </Decision>
  );

  return (
    <View class="min-h-0 flex-1" onLayout={(event) => width.set(event.bounds.size.width)}>
      <View class="min-h-0 flex-1 flex-row">
        <If when={wide() || !reading()}>
          <ListPane
            list={list}
            narrowed={narrowed()}
            current={detail()?.key ?? null}
            class={wide() ? "w-[42%] min-w-85 max-w-155 shrink-0" : "flex-1"}
            listRef={(view) => (listView = view)}
            filterRef={(field) => (filter = field)}
            onNarrow={(change) => narrowed.set({ ...narrowed(), ...change })}
            onPick={(key) => {
              pick(key);
              reading.set(true);
            }}
            onLeave={() => filter?.blur()}
          />
        </If>
        <If when={wide() || reading()}>
          <View class="min-h-0 min-w-0 flex-1" role="region" accessibilityLabel={all() ? "The picked run" : "The picked question"}>
            <Each of={detail() ? [detail()!] : []} key={(at) => `${at.run}\n${at.question?.key ?? ""}`}>
              {(at) => (
                <If when={at().question} else={<Run server={server} run={at().run} context={<Back />} linked={link} onOpenRun={openRun} />}>
                  {(asked) => <Asked question={asked()} run={at().run} />}
                </If>
              )}
            </Each>
            <If when={detail() === null && !all() && facts().state === "shown"}>
              <QueueClear answered={facts().answered} hidden={facts().waiting} onShowAll={() => narrowed.set({ ...everything, newestFirst: narrowed().newestFirst })} />
            </If>
          </View>
        </If>
      </View>
      <If when={wide() && facts().state === "shown"}>
        <View class="shrink-0 flex-row flex-wrap items-center gap-x-4 gap-y-1 border-t border-border px-3 py-1.5" role="group" accessibilityLabel="Keyboard shortcuts">
          <Hint keys={["J", "K"]}>move</Hint>
          <If when={detail()?.question?.open}>
            <Hint keys={["1–9"]}>pick a choice</Hint>
            <Hint keys={["Enter"]}>confirm</Hint>
            <Hint keys={["Esc"]}>cancel</Hint>
          </If>
          <If when={linked()() ?? detail()?.question?.links[0]}>
            <Hint keys={["L"]}>open linked item</Hint>
          </If>
          <If when={detail()?.question?.open}>
            <Hint keys={["R"]}>reason</Hint>
            <Hint keys={["O"]}>open run</Hint>
          </If>
          <Hint keys={["/"]}>filter</Hint>
        </View>
      </If>
    </View>
  );
}
