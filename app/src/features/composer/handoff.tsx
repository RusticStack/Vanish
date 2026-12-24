import { computed, signal, Text, View } from "nsh";
import { findThread } from "../../shell/api";
import { addElsewhere } from "../../shell/projects";
import { Button, Select, Spinner } from "../../ui";
import type { HandoffPlace } from "./data";
import { RequestFrame, type RequestCardProps } from "./request-frame";
import { answerOnce } from "./state";

const isOpen = (place: HandoffPlace) => !place.problem || place.addTo !== null;

/** The agent asks to go on with this chat on another machine. */
export function HandoffCard(props: RequestCardProps) {
  const places = () => props.request.handoff!.places;
  const machine = signal<string | null>(null);
  const project = signal<string | null>(null);
  const place = computed(() => places()?.find((item) => item.environmentId === machine()) ?? places()?.find((item) => !item.problem) ?? places()?.find(isOpen));
  const needsProject = () => (place()?.projects.length ?? 0) > 0;
  const chosen = () => place()?.projects.find((item) => item.id === project());
  const ready = () => !props.disabled && !!place() && isOpen(place()!) && (!needsProject() || !!chosen());
  const move = () => {
    const to = place();
    if (!to || !ready()) return;
    const { chat } = props.request;
    const go = (projectId: string | null) => void answerOnce(props.state, props.request, () => props.data.answerHandoff(props.request, { environmentId: to.environmentId, projectId }));
    const project = to.addTo !== null && findThread(chat)?.projectId;
    if (project) addElsewhere({ server: chat.server, projectId: project }, to.addTo!, go);
    else go(chosen()?.id ?? null);
  };
  const decline = () => void answerOnce(props.state, props.request, () => props.data.answerHandoff(props.request, null));
  return (
    <RequestFrame
      icon="monitor-up"
      title="Move this chat to another machine?"
      onFold={props.onFold}
      problem={props.request.problem ?? props.state.failures().get(props.request.id)}
      footer={
        <>
          <Button size="sm" label={place()?.addTo ? "Add project and move" : "Move"} disabled={!ready()} onPress={move} />
          <Button size="sm" variant="outline" label="Not now" disabled={props.disabled} onPress={decline} />
        </>
      }
    >
      <Text class="text-sm text-muted-foreground">It moves with its conversation and its code, uncommitted changes included. This copy becomes read-only.</Text>
      <If when={places() === null}>
        <View class="flex-row items-center gap-2">
          <Spinner size="sm" tone="muted" />
          <Text class="text-sm text-muted-foreground">Asking linked machines…</Text>
        </View>
      </If>
      <If when={places()?.length === 0}>
        <Text class="text-sm text-foreground">No other machine is linked.</Text>
      </If>
      <If when={(places()?.length ?? 0) > 0}>
        <View class="flex-row flex-wrap gap-2">
          <Select
            accessibilityLabel="Machine"
            size="compact"
            value={place()?.environmentId ?? null}
            placeholder="Choose a machine"
            options={(places() ?? []).map((item) => ({ value: item.environmentId, label: item.label, description: item.problem ?? undefined, icon: "server" as const, disabled: !isOpen(item) }))}
            onChange={(id) => {
              machine.set(id);
              project.set(null);
            }}
          />
          <If when={needsProject()}>
            <Select
              accessibilityLabel="Project"
              size="compact"
              value={chosen()?.id ?? null}
              placeholder="Choose a project"
              options={(place()?.projects ?? []).map((item) => ({ value: item.id, label: item.title, description: item.path }))}
              onChange={project.set}
            />
          </If>
        </View>
      </If>
    </RequestFrame>
  );
}
