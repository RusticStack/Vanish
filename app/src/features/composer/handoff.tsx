import { computed, effect, signal, Text, View } from "nsh";
import { findThread, MoveTarget, moveTarget } from "../../shell/api";
import { addElsewhere } from "../../shell/projects";
import { Button, Select, Spinner } from "../../ui";
import type { HandoffPlace } from "./data";
import { RequestFrame, type RequestCardProps } from "./request-frame";
import { answerOnce } from "./state";

const isOpen = (place: HandoffPlace) => !place.problem || !!place.addTo;

/** The agent asks to go on with this chat on another machine. */
export function HandoffCard(props: RequestCardProps) {
  const review = () => props.request.handoff;
  const places = () => review()?.places ?? null;
  const machine = signal<string | null>(null);
  const place = computed(() => places()?.find((item) => item.environmentId === machine() && isOpen(item)));
  effect(() => {
    if (machine() !== null) return;
    const available = places()?.find((item) => !item.problem) ?? (!review()?.checking && places()?.find(isOpen));
    if (available) machine.set(available.environmentId);
  });
  const { chat, id } = props.request;
  const choice = moveTarget(place, review, JSON.stringify([chat.server, chat.thread, id]));
  const refresh = () => {
    choice.reset();
    props.data.refreshHandoff(props.request);
  };
  const ready = () => !props.disabled && (!!place()?.addTo || (!!choice.account() && choice.valid()));
  const move = () => {
    const to = place();
    if (!to || !ready()) return;
    if (to.addTo) {
      const projectId = findThread(chat)?.projectId;
      if (projectId) addElsewhere({ server: chat.server, projectId }, to.addTo, refresh);
      return;
    }
    const selection = choice.account()?.selection;
    if (selection) void answerOnce(props.state, props.request, async () => {
      const note = choice.take();
      await props.data.answerHandoff(props.request, selection, note.prompt, note.revision);
      note.done();
    });
  };
  const decline = () => void answerOnce(props.state, props.request, () => props.data.answerHandoff(props.request, null));
  return (
    <RequestFrame
      icon="monitor-up"
      title="Move this chat to another machine?"
      onFold={props.onFold}
      problem={props.request.problem ?? review()?.problem ?? props.state.failures().get(props.request.id)}
      footer={
        <>
          <Button size="sm" label={place()?.addTo ? "Add project…" : "Move"} disabled={!ready()} onPress={move} />
          <Button size="sm" variant="ghost" label="Refresh" disabled={props.disabled || places() === null} onPress={refresh} />
          <Button size="sm" variant="outline" label="Not now" disabled={props.disabled} onPress={decline} />
        </>
      }
    >
      <Text class="text-sm text-muted-foreground">It moves with its conversation and its code, uncommitted changes included. This copy becomes read-only.</Text>
      <If when={places() === null || review()?.checking}>
        <View class="flex-row items-center gap-2">
          <Spinner size="sm" tone="muted" />
          <Text class="text-sm text-muted-foreground">Asking linked machines…</Text>
        </View>
      </If>
      <If when={places()?.length === 0 && !review()?.checking && !review()?.problem}>
        <Text class="text-sm text-foreground">No other machine is linked.</Text>
      </If>
      <If when={(places()?.length ?? 0) > 0}>
        <View class="gap-2">
          <Select
            accessibilityLabel="Machine"
            disabled={props.disabled}
            size="compact"
            value={place()?.environmentId ?? null}
            placeholder="Choose a machine"
            options={(places() ?? []).map((item) => ({ value: item.environmentId, label: item.label, description: item.problem ?? undefined, icon: "server" as const, disabled: !isOpen(item) }))}
            onChange={(id) => {
              machine.set(id);
              choice.reset();
            }}
          />
          <If when={place() && !place()?.addTo}>
            <MoveTarget choice={choice} disabled={props.disabled} />
          </If>
        </View>
      </If>
    </RequestFrame>
  );
}
