// Lets a thread go on on another computer, with its conversation and its code.
import { computed, signal, Text, untracked, View } from "nsh";
import { findThread, MoveTarget, moveTarget, type ChatRef } from "../../shell/api";
import { movingAway } from "../../shell/moved";
import { Button, Dialog, RadioGroup, Spinner } from "../../ui";
import { addElsewhere } from "./add-project";
import { sidebarData, type ThreadPlace } from "./data";

const isOpen = (place: ThreadPlace) => place.problem == null || !!place.addTo;

function Form(props: { chat: ChatRef }) {
  const chat = untracked(() => props.chat);
  const places = signal<readonly ThreadPlace[] | null>(null);
  const picked = signal<string | null>(null);
  const busy = signal(false);
  const problem = signal<string | null>(null);
  const say = (error: unknown) => problem.set(error instanceof Error ? error.message : String(error));
  const close = () => movingAway.set(null);

  const open = computed(() => (places() ?? []).filter(isOpen));
  const place = computed(() => open().find((one) => one.environmentId === picked()) ?? (open().length === 1 ? open()[0] : undefined));
  const choice = moveTarget(place);
  const refresh = () => {
    choice.reset();
    problem.set(null);
    places.set(null);
    void sidebarData().places(chat).then(places.set, say);
  };
  refresh();
  const ready = () => !!place()?.addTo || !!choice.account();
  const move = async () => {
    const to = untracked(place);
    const selection = untracked(choice.account)?.selection;
    if (!to || !untracked(ready) || untracked(busy)) return;
    if (to.addTo) {
      const projectId = untracked(() => findThread(chat)?.projectId);
      if (!projectId) return;
      close();
      addElsewhere({ server: chat.server, projectId }, to.addTo, () => movingAway.set(chat));
      return;
    }
    if (!selection) return;
    busy.set(true);
    problem.set(null);
    try {
      await sidebarData().moveAway(chat, selection);
      close();
    } catch (error) {
      say(error);
      busy.set(false);
    }
  };
  return (
    <Dialog
      open
      title="Continue on another machine"
      description="The thread moves with its conversation and its code, including commits you have not pushed and uncommitted changes. This copy becomes read-only."
      dismissible={!busy()}
      onOpenChange={(open) => !open && close()}
      footer={
        <>
          <If when={places() !== null || problem() !== null}>
            <Button variant="ghost" label="Refresh" disabled={busy()} onPress={refresh} />
          </If>
          <Button variant="outline" label="Cancel" disabled={busy()} onPress={close} />
          <Button label={place()?.addTo ? "Add project…" : place() ? `Move to ${place()!.label}` : "Move thread"} loading={busy()} disabled={!ready()} onPress={() => void move()} />
        </>
      }
    >
      <If when={places() === null && problem() === null}>
        <View class="flex-row items-center gap-2">
          <Spinner size="sm" tone="muted" />
          <Text class="text-sm text-muted-foreground">Asking your other machines…</Text>
        </View>
      </If>
      <If when={places()?.length === 0}>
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
    </Dialog>
  );
}

export function PlaceDialog() {
  return <If when={movingAway()}>{(chat) => <Form chat={chat()} />}</If>;
}
