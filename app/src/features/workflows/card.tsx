// Everything about one step of a run: what an agent said, what was answered, why it failed.
import { signal, Text, View, type JSX } from "nsh";
import { client, findThread, timeAgo } from "../../shell/api";
import { Button, cx, Icon, Input, ProviderIcon, toast } from "../../ui";
import type { WorkflowCard, WorkflowPause, WorkflowQuestion } from "./data";
import { Markdown } from "./markdown";
import { agentChat, openAgent, openWeb } from "./open";
import { Chip, Facts, ReferenceChip, TextButton } from "./parts";
import { reasons, send, sending } from "./state";
import { agentNow, wakes } from "./timeline";
import { duration, lasted, nthTry, wholeSeconds } from "./words";

function Head(props: { mark?: JSX.Element; name: string; sub: string; action?: JSX.Element }) {
  return (
    <View class="min-w-0">
      <View class="min-w-0 flex-row items-center gap-2">
        {props.mark}
        <Text class="min-w-0 flex-1 truncate text-base font-semibold leading-6 text-foreground" role="header">
          {props.name}
        </Text>
        {props.action}
      </View>
      <If when={props.sub}>
        <Text class="mt-0.5 text-xs text-muted-foreground">{props.sub}</Text>
      </If>
    </View>
  );
}

function Mark(props: { server: string; card: WorkflowCard }) {
  const under = () => props.card.endedAt == null;
  const provider = () => (props.card.agent ? findThread(agentChat(props.server, props.card.agent))?.provider : undefined);
  return (
    <>
      <If when={props.card.kind === "agent"}>
        <If when={provider()} else={<Icon name="bot" tone={under() ? "info" : "muted"} />}>
          {(name) => <ProviderIcon provider={name()} />}
        </If>
      </If>
      <If when={props.card.kind === "run"}>
        <Chip workflow={props.card.workflow ?? props.card.name} />
      </If>
      <If when={under() && (props.card.kind === "sleep" || props.card.kind === "wait")}>
        <Icon name={props.card.kind === "sleep" ? "moon" : "hourglass"} size="sm" />
      </If>
      <If when={under() && props.card.kind === "step"}>
        <View class="size-1.5 rounded-full bg-info" />
      </If>
      <If when={props.card.kind === "end" && props.card.tone === "done"}>
        <Icon name="check" size="sm" tone="success" />
      </If>
    </>
  );
}

function sub(server: string, card: WorkflowCard, now: number): string {
  const under = card.endedAt == null;
  const length = duration(lasted(card.startedAt, card.endedAt, now));
  const tries = card.attempts > 1 ? nthTry(card.attempts) : null;
  const joined = (...parts: (string | null | undefined)[]) => parts.filter(Boolean).join(" · ");
  switch (card.kind) {
    case "agent": {
      const elsewhere = card.agent?.environment;
      const label = elsewhere && (client().connections().find((connection) => connection.server === elsewhere)?.label ?? elsewhere);
      return joined(under ? (agentNow(server, card.agent)?.text ?? card.words) : card.words, length, tries, label && `on ${label}`);
    }
    case "sleep":
      return card.wakesAt != null ? wakes(card.wakesAt, now) : joined(card.words, length);
    case "wait":
      return under && !card.words ? `${length} so far` : joined(card.words, length);
    case "run":
      return joined(card.workflow, card.words);
    case "step":
      return under ? joined(`running for ${length}`, tries) : joined(card.words, length, tries);
    case "end":
      return timeAgo(card.startedAt, now);
    case "quick":
    case "pause":
      return "";
    default:
      return joined(card.words, length);
  }
}

/** What somebody answered. */
function Answered(props: { card: WorkflowCard; now: number }) {
  return (
    <If when={props.card.answer}>
      {(answer) => (
        <View class="mt-3 gap-1">
          <Text class="text-sm text-foreground">
            {answer().who ?? "You"} said <Text class="font-semibold">{answer().choice}</Text>
            {answer().reason ? `: ${answer().reason}` : "."}
          </Text>
          <If when={answer().at}>{(at) => <Text class="text-xs text-muted-foreground">answered {timeAgo(at(), props.now)}</Text>}</If>
        </View>
      )}
    </If>
  );
}

/** What went wrong is left out when `told`, the reason of the pause above, says the same. */
export function StepCard(props: { server: string; card: WorkflowCard; told?: string | null; now: number; onOpenRun: (run: string) => void }) {
  const all = signal(false);
  const said = () => (all() ? props.card.said : (props.card.start ?? props.card.said));
  return (
    <View class="min-w-0" role="group" accessibilityLabel={props.card.name}>
      <Head
        mark={<Mark server={props.server} card={props.card} />}
        name={props.card.name}
        sub={sub(props.server, props.card, props.now)}
        action={
          <>
            <If when={props.card.agent}>
              {(agent) => (
                <Button size="xs" variant="ghost-muted" trailingIcon="arrow-up-right" label={props.card.endedAt == null ? "Watch live" : "Transcript"} onPress={() => openAgent(props.server, agent())} />
              )}
            </If>
            <If when={props.card.run}>{(run) => <Button size="xs" variant="outline" label="Open run" onPress={() => props.onOpenRun(run())} />}</If>
          </>
        }
      />
      <If when={props.card.problem === props.told ? null : props.card.problem}>
        {(problem) => (
          <View class="mt-3 flex-row gap-1.5">
            <If when={props.card.tone === "failed"}>
              <Icon name="circle-alert" size="sm" tone="destructive" class="mt-0.5" />
            </If>
            <Text class={cx("min-w-0 flex-1 text-sm", props.card.tone === "failed" ? "text-destructive-foreground" : "text-foreground")}>
              {problem()}
            </Text>
          </View>
        )}
      </If>
      <Answered card={props.card} now={props.now} />
      <If when={said()}>
        {(text) => (
          <View class="mt-3 gap-1 border-t border-border/60 pt-3">
            <Markdown text={text()} server={props.server} />
            <If when={props.card.start}>
              <TextButton label={all() ? "Show less" : "Show more"} onPress={() => all.set(!all())} />
            </If>
          </View>
        )}
      </If>
      <Facts facts={props.card.facts} />
      <View class={props.card.steps.length > 0 ? "mt-3 gap-3" : ""}>
        <Each of={props.card.steps} key={(step) => step.name}>
          {(step) => (
            <View>
              <Text class="text-sm font-semibold text-foreground">{step().name}</Text>
              <Facts facts={step().facts} />
            </View>
          )}
        </Each>
      </View>
      <If when={props.card.references.length > 0}>
        <View class="mt-4 flex-row flex-wrap gap-1.5">
          <Each of={props.card.references} key={(reference) => reference.key}>
            {(reference) => <ReferenceChip server={props.server} reference={reference()} small />}
          </Each>
        </View>
      </If>
    </View>
  );
}

/** Why a run is paused, and the way on. */
export function PauseCard(props: { pause: WorkflowPause; retired: boolean; now: number; busy: boolean; onResume: () => void }) {
  const next = () => {
    const at = props.pause.resumesAt;
    if (props.retired) return "cannot go on until its workflow version is registered again";
    if (at == null) return "waits for you to resume it";
    return at > props.now ? `tries again by itself in ${duration(wholeSeconds(at - props.now))}` : "about to try again by itself";
  };
  return (
    <View role="group" accessibilityLabel="Why it paused">
      <Head
        mark={<Icon name="circle-alert" size="sm" tone="destructive" />}
        name={props.pause.step ? `Paused at ${props.pause.step}` : "Paused"}
        sub={[props.pause.attempts > 0 ? nthTry(props.pause.attempts) : null, timeAgo(props.pause.at, props.now), next()].filter(Boolean).join(" · ")}
        action={<Button size="xs" label="Resume" disabled={props.retired} loading={props.busy} onPress={props.onResume} />}
      />
      <If when={props.pause.reason}>
        {(reason) => (
          <Text class="mt-3 text-sm text-foreground">
            {reason()}
          </Text>
        )}
      </If>
      <If when={props.pause.kept}>
        <Text class="mt-2 text-xs text-muted-foreground">Only the failed step runs again; what finished before it is kept.</Text>
      </If>
    </View>
  );
}

/** A question of the run, answered right here. */
export function QuestionCard(props: { server: string; question: WorkflowQuestion; now: number }) {
  const { key } = props.question;
  const missing = signal<string | null>(null);
  const busy = () => sending.of(key) !== null;
  const choose = async (choice: WorkflowQuestion["choices"][number]) => {
    if (choice.needsReason && !reasons.of(key)?.trim()) {
      missing.set(choice.value);
      reasons.set(key, reasons.of(key) ?? "");
      return;
    }
    missing.set(null);
    const failure = await send(props.server, props.question, choice.value);
    if (failure) toast({ type: "error", title: "Could not answer the question", description: failure });
  };
  return (
    <View class="rounded-xl border border-warning/30 bg-warning-surface px-3 py-2.5" role="group" accessibilityLabel={props.question.title} selectable>
      <View class="flex-row items-center gap-2">
        <Text class="text-xs font-medium text-warning-foreground">Needs you</Text>
        <Text class="min-w-0 flex-1 truncate text-xs text-muted-foreground">asked {timeAgo(props.question.askedAt, props.now)} · the run waits for you</Text>
      </View>
      <Text class="mt-1 text-sm font-semibold text-foreground" role="header">
        {props.question.title}
      </Text>
      <If when={props.question.body}>{(body) => <Markdown text={body()} server={props.server} class="mt-1" />}</If>
      <If when={props.question.links.length > 0}>
        <View class="mt-2 flex-row flex-wrap gap-2">
          <Each of={props.question.links} key={(link) => link.url}>
            {(link) => <Button size="sm" variant="outline" label={link().label} trailingIcon="external-link" onPress={() => void openWeb(link().url, props.server)} />}
          </Each>
        </View>
      </If>
      <View class="mt-2.5 flex-row flex-wrap items-start gap-2">
        <Each of={props.question.choices} key={(choice) => choice.value}>
          {(choice, index) => (
            <View class="items-start gap-1">
              <Button size="sm" variant={index() === 0 ? "default" : "outline"} label={choice().value} disabled={busy()} onPress={() => void choose(choice())} />
              <If when={choice().description}>{(text) => <Text class="max-w-60 text-xs text-muted-foreground">{text()}</Text>}</If>
            </View>
          )}
        </Each>
      </View>
      <View class="mt-2 flex-row flex-wrap gap-4">
        <If when={reasons.of(key) === null}>
          <TextButton plain label="Add a reason" disabled={busy()} onPress={() => reasons.set(key, "")} />
        </If>
        <If when={props.question.agent}>{(agent) => <TextButton plain label="Ask the agent first" onPress={() => openAgent(props.server, agent())} />}</If>
      </View>
      <If when={reasons.of(key) !== null}>
        <View class="mt-2 gap-1">
          <Input
            size="sm"
            autoFocus
            value={reasons.of(key) ?? ""}
            disabled={busy()}
            accessibilityLabel={`Reason for ${props.question.title}`}
            placeholder="Why, in a sentence. It goes with whichever answer you pick."
            onChange={(text) => reasons.set(key, text)}
          />
          <If when={missing() !== null && !reasons.of(key)?.trim()}>
            <Text class="text-xs text-muted-foreground">{missing()} needs a reason.</Text>
          </If>
        </View>
      </If>
    </View>
  );
}
