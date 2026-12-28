// Lets a thread go on on another computer, with its conversation and its code.
import { cleanup, computed, signal, Text, untracked, View } from "nsh";
import type { ComposerHandoffAsk } from "vanish-native";
import { confirm, findThread, MoveTarget, moveTarget, movingAway, type MoveChoice } from "../../shell/api";
import { Button, Dialog, RadioGroup, ScrollArea, Spinner } from "../../ui";
import { addElsewhere } from "./add-project";
import { sidebarData, type ThreadPlace } from "./data";

const isOpen = (place: ThreadPlace) => place.problem == null || !!place.addTo;

function Form(props: { request: MoveChoice }) {
  const request = untracked(() => props.request);
  const { chat, schedule } = request;
  const review = signal<ComposerHandoffAsk | null>(null);
  const places = () => review()?.places ?? null;
  const picked = signal<string | null>(null);
  const busy = signal(false);
  const problem = signal<string | null>(null);
  const say = (error: unknown) => problem.set(error instanceof Error ? error.message : String(error));
  const close = () => movingAway.set(null);

  const open = computed(() => (places() ?? []).filter(isOpen));
  const place = computed(() => open().find((one) => one.environmentId === picked()));
  const choice = moveTarget(place, review, JSON.stringify([chat.server, chat.thread]));
  let generation = 0;
  let stop: (() => void) | undefined;
  cleanup(() => { ++generation; stop?.(); });
  const refresh = () => {
    choice.reset();
    problem.set(null);
    review.set(null);
    const mine = ++generation;
    stop?.();
    try {
      stop = sidebarData().places(chat, (options) => {
        if (mine !== generation) return;
        review.set(options);
        if (options.problem) problem.set(options.problem);
        const eligible = options.places?.filter(isOpen) ?? [];
        if (untracked(picked) === null && eligible.length === 1 && !eligible[0]!.addTo) picked.set(eligible[0]!.environmentId);
      }, schedule?.run);
    } catch (error) {
      say(error);
    }
  };
  refresh();
  const ready = () => !!place()?.addTo || (!!choice.account() && choice.valid());
  const button = () => {
    if (place()?.addTo) return "Add project…";
    if (schedule) return schedule.stopFirst ? "Stop, then move…" : "Schedule move";
    return place() ? `Move to ${place()!.label}` : "Move thread";
  };
  const move = async () => {
    const to = untracked(place);
    const selection = untracked(choice.account)?.selection;
    if (!to || !untracked(ready) || untracked(busy)) return;
    if (to.addTo) {
      const projectId = untracked(() => findThread(chat)?.projectId);
      if (!projectId) return;
      close();
      addElsewhere({ server: chat.server, projectId }, to.addTo, () => movingAway.set(request));
      return;
    }
    if (!selection) return;
    busy.set(true);
    problem.set(null);
    try {
      if (schedule?.stopFirst) {
        const agreed = await confirm({
          title: `Stop this turn and move to ${to.label}?`,
          description: "Vanish will wait for the agent to stop before moving. Cancelling the move later won’t restart this turn.",
          confirmLabel: "Stop, then move",
          destructive: true,
        });
        if (!agreed) {
          busy.set(false);
          return;
        }
      }
      const note = choice.take();
      await sidebarData().moveAway(chat, selection, schedule?.stopFirst, note.prompt, note.revision);
      note.done();
      close();
    } catch (error) {
      say(error);
      busy.set(false);
    }
  };
  return (
    <Dialog
      open
      size="lg"
      title={schedule ? (schedule.stopFirst ? "Stop, then move" : "Move after this turn") : "Continue on another machine"}
      description="The thread moves with its conversation and its code, including commits you have not pushed and uncommitted changes. This copy becomes read-only."
      dismissible={!busy()}
      onOpenChange={(open) => !open && close()}
      footer={
        <>
          <If when={places() !== null || problem() !== null}>
            <Button variant="ghost" label="Refresh" disabled={busy()} onPress={refresh} />
          </If>
          <Button variant="outline" label="Cancel" disabled={busy()} onPress={close} />
          <Button label={button()} loading={busy()} disabled={!ready()} onPress={() => void move()} />
        </>
      }
    >
      <ScrollArea class="min-h-0 shrink" contentClass="gap-3">
        <If when={schedule}>
          <Text class="text-sm text-muted-foreground">New instructions cancel the move. You can also cancel it from the thread.</Text>
        </If>
        <If when={(places() === null || review()?.checking) && problem() === null}>
          <View class="flex-row items-center gap-2">
            <Spinner size="sm" tone="muted" />
            <Text class="text-sm text-muted-foreground">Asking your other machines…</Text>
          </View>
        </If>
        <If when={places()?.length === 0 && !review()?.checking && !problem()}>
          <Text class="text-sm text-muted-foreground">None of your other machines answers right now.</Text>
        </If>
        <If when={(places()?.length ?? 0) > 0}>
          <RadioGroup
            accessibilityLabel="Machine to continue on"
            value={place()?.environmentId ?? ""}
            options={(places() ?? []).map((one) => ({ value: one.environmentId, label: one.label, description: one.problem ?? undefined, disabled: busy() || !isOpen(one) }))}
            onChange={(id) => {
              picked.set(id);
              choice.reset();
            }}
          />
        </If>
        <If when={place() && !place()?.addTo}>
          <MoveTarget choice={choice} disabled={busy()} />
        </If>
        <If when={problem()}>{(text) => <Text class="text-sm text-destructive-foreground" accessibilityLiveRegion="assertive">{text()}</Text>}</If>
      </ScrollArea>
    </Dialog>
  );
}

export function PlaceDialog() {
  return <If when={movingAway()}>{(request) => <Form request={request()} />}</If>;
}
