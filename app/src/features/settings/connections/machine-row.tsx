// One computer: where it is, how the connection is doing, and what can be done about it.
import { computed, signal, Text, View } from "nsh";
import { Button as Press } from "nsh/base";
import { confirm, isUpdating, prompt, whileUpdating } from "../../../shell/api";
import { useClock } from "../../../shell/time";
import { Button, Checkbox, cx, Dialog, focusRing, Icon, Menu, Spinner, Switch } from "../../../ui";
import { attempt, useCopy } from "../accounts/parts";
import { versionLabel } from "../accounts/words";
import type { Diagnosis, Machine } from "./data";
import { iconEntry, machineIcon } from "./machine-icon";
import { connectionsData } from "./source";

function phaseLabel(machine: Machine) {
  if (!machine.enabled) return machine.phase === "offline" ? "Offline" : "Off";
  switch (machine.phase) {
    case "connected":
      return machine.activity ?? "Connected";
    case "connecting":
      return machine.activity ?? "Connecting…";
    case "reconnecting":
      return "Reconnecting";
    case "failed":
      return "Not connected";
    case "offline":
      return "Offline";
    case "off":
      return "Off";
  }
}

/** Counts down once a second, and only while a retry is planned. */
function Retry(props: { at: number }) {
  const now = useClock(1000);
  const seconds = () => Math.ceil((props.at - now()) / 1000);
  return <Text class="text-xs text-muted-foreground">{seconds() > 0 ? `Trying again in ${seconds()}s` : "Trying again"}</Text>;
}

const marks = {
  ok: { icon: "check", tone: "success", words: "" },
  failed: { icon: "x", tone: "destructive", words: "Failed" },
  unchecked: { icon: "minus", tone: "muted", words: "Not reached" },
} as const;

const diagnosisText = (label: string, diagnosis: Diagnosis) =>
  [
    `${label}: ${diagnosis.headline}`,
    ...diagnosis.hops.map((hop) => `- ${hop.label}: ${{ ok: "ok", failed: "failed", unchecked: "not reached" }[hop.result]}`),
    ...diagnosis.facts.map((fact) => `${fact.label}: ${fact.value}`),
  ].join("\n");

function DiagnosisPanel(props: { machine: Machine; diagnosis: Diagnosis }) {
  const data = connectionsData();
  const { copied, copy } = useCopy();
  return (
    <View class="gap-3 rounded-lg border border-border bg-muted p-3">
      <If when={props.diagnosis.hops.length > 0}>
        <View class="gap-1" role="list" accessibilityLabel="What was tried">
          <Each of={props.diagnosis.hops} key={(hop) => hop.label}>
            {(hop) => (
              <View class="flex-row items-center gap-2">
                <Icon name={marks[hop().result].icon} size="xs" tone={marks[hop().result].tone} />
                <Text class={cx("text-xs", hop().result === "failed" ? "text-destructive-foreground" : "text-foreground")}>{hop().label}</Text>
                <Text class="text-xs text-muted-foreground">{marks[hop().result].words}</Text>
              </View>
            )}
          </Each>
        </View>
      </If>
      <If when={props.diagnosis.steps.length > 0}>
        <View class="gap-1">
          <Text class="text-xs font-medium text-foreground">What to try</Text>
          <Each of={props.diagnosis.steps.map((text, index) => ({ text, number: index + 1 }))} key={(step) => step.number}>
            {(step) => (
              <View class="flex-row gap-2">
                <Text class="text-xs text-muted-foreground">{`${step().number}.`}</Text>
                <Text class="min-w-0 flex-1 text-xs text-muted-foreground">{step().text}</Text>
              </View>
            )}
          </Each>
        </View>
      </If>
      <If when={props.diagnosis.facts.length > 0}>
        <View class="gap-1">
          <Each of={props.diagnosis.facts} key={(fact) => fact.label}>
            {(fact) => (
              <View class="flex-row gap-2">
                <Text class="w-20 shrink-0 text-xs text-muted-foreground">{fact().label}</Text>
                <Text class="min-w-0 flex-1 font-mono text-xs text-foreground">{fact().value}</Text>
              </View>
            )}
          </Each>
        </View>
      </If>
      <View class="flex-row flex-wrap gap-2">
        <Button size="sm" variant="outline" icon="refresh-cw" label="Try now" onPress={() => void attempt("Could not connect", () => data.retry(props.machine.id))} />
        <Button size="sm" variant="outline" icon={copied() ? "check" : "copy"} label={copied() ? "Copied" : "Copy details"} onPress={() => copy(diagnosisText(props.machine.label, props.diagnosis))} />
      </View>
    </View>
  );
}

function RemoveDialog(props: { machine: Machine; open: boolean; onClose: () => void }) {
  const data = connectionsData();
  const uninstall = signal(false);
  const working = signal(false);
  const remove = async () => {
    working.set(true);
    const done = await attempt("Could not remove the server", () => data.remove(props.machine.id, uninstall()));
    working.set(false);
    if (done) props.onClose();
  };
  return (
    <Dialog
      open={props.open}
      onOpenChange={(open) => {
        if (!open) props.onClose();
      }}
      title={`Remove “${props.machine.label}”?`}
      description={props.machine.kind === "ssh" ? "Its projects and chats stay on the server. To send any waiting changes, reconnect to the original server first." : "This removes the saved connection. To send any waiting changes, reconnect to the original computer first. Turn it on again to connect as a new computer."}
      footer={
        <>
          <Button variant="outline" label="Cancel" onPress={props.onClose} />
          <Button variant="destructive" label="Remove" loading={working()} onPress={() => void remove()} />
        </>
      }
    >
      <If when={props.machine.kind === "ssh" && props.machine.managed}><Checkbox label="Also stop Vanish there and remove its program" checked={uninstall()} onChange={uninstall.set} /></If>
    </Dialog>
  );
}

function StopDialog(props: { machine: Machine; open: boolean; onClose: () => void }) {
  const data = connectionsData();
  return (
    <Dialog
      open={props.open}
      onOpenChange={(open) => {
        if (!open) props.onClose();
      }}
      title={`Stop Vanish on “${props.machine.label}”?`}
      description="Agents and terminals running there stop too. Closing this app or switching the server off leaves them running."
      footer={
        <>
          <Button variant="outline" label="Cancel" onPress={props.onClose} />
          <Button
            variant="destructive"
            label="Stop"
            onPress={() => {
              props.onClose();
              void attempt("Could not stop Vanish there", () => data.stop(props.machine.id));
            }}
          />
        </>
      }
    />
  );
}

export function MachineRow(props: { machine: Machine }) {
  const data = connectionsData();
  const details = signal(false);
  const asking = signal<"stop" | "remove" | null>(null);
  const at = () => props.machine;
  const ssh = () => at().kind === "ssh";
  const wsl = () => at().kind === "wsl";
  const busy = () => at().phase === "connecting" || (at().phase === "connected" && at().activity !== null);
  const updatable = computed(() => at().enabled && at().updateAvailable && at().phase === "connected");
  const usable = () => at().enabled || (at().phase !== "offline" && at().hint === null);
  // The state first: a narrow window cuts off the end.
  const subtitle = () =>
    [phaseLabel(at()), at().address !== at().label && at().address, at().phase === "connected" && at().updateAvailable ? versionLabel(at().version) : null].filter(Boolean).join(" · ");
  const rename = async () => {
    const { id, label } = at();
    const name = await prompt({ title: `Rename “${label}”`, label: "Name", value: label, emptyMeans: "Its own name", confirmLabel: "Rename" });
    if (name !== null) void attempt("Could not rename the computer", () => data.rename(id, name));
  };
  const toggle = async (enabled: boolean) => {
    const { id, label, managed, phase } = at();
    // Off is off here, as for this computer: nothing of Vanish goes on in the background of this PC.
    const ends = wsl() && !enabled && managed && phase === "connected";
    if (ends && !(await confirm({ title: `Stop running agents in ${label}?`, description: "Agents and terminals running there stop. Projects and chats stay.", confirmLabel: "Turn off", destructive: true }))) return;
    void attempt("Could not change the connection", () => (ends ? data.stop(id) : data.setEnabled(id, enabled)));
  };
  const uninstall = async () => {
    const { id, label } = at();
    if (!(await confirm({ title: `Remove Vanish from ${label}?`, description: "Agents and terminals running there stop, and the program is removed. Projects and chats stay, and are back when you switch it on again.", confirmLabel: "Remove", destructive: true }))) return;
    void attempt("Could not remove Vanish there", () => data.remove(id, true));
  };
  return (
    <View class="gap-2 border-t border-border px-4 py-2.5 first:border-t-0">
      <View class="flex-row items-center gap-3">
        <Icon name={machineIcon(at())} class={at().enabled ? "" : "opacity-64"} />
        <View class={cx("min-w-0 flex-1", !at().enabled && "opacity-64")}>
          <View class="flex-row items-center gap-1.5">
            <Text class="min-w-0 shrink text-sm font-medium text-foreground truncate">{at().label}</Text>
            <If when={at().pinned}><Icon name="pin" size="xs" /></If>
          </View>
          <View class="flex-row items-center gap-1.5">
            <If when={busy()}><Spinner size="xs" /></If>
            <If when={at().enabled && at().phase === "connected" && !busy()}><Icon name="circle-check" size="xs" tone="success" /></If>
            <Text class={cx("min-w-0 shrink text-xs text-muted-foreground", at().hint === null && "truncate")} accessibilityLiveRegion="polite">{at().hint ?? subtitle()}</Text>
          </View>
        </View>
        <If when={updatable()}><Button size="xs" variant="outline" icon="circle-arrow-up" label="Update" loading={isUpdating(at().id)} accessibilityLabel={`Update Vanish on ${at().label}`} hint="An older Vanish runs there" onPress={() => void attempt("Could not update Vanish there", () => whileUpdating(at().id, () => data.update(at().id)))} /></If>
        <Switch size="sm" checked={at().enabled} disabled={!usable()} accessibilityLabel={`Connect to ${at().label}`} onChange={(enabled) => void toggle(enabled)} />
        <Menu
          placement="top"
          align="end"
          trigger={<Button size="icon-xs" variant="ghost-muted" icon="ellipsis" accessibilityLabel={`More for ${at().label}`} hint="More" />}
          items={[
            { label: at().pinned ? "Unpin" : "Pin", icon: at().pinned ? "pin-off" : "pin", onSelect: () => void attempt("Could not change the order", () => data.setPinned(at().id, !at().pinned)) },
            iconEntry(at(), data),
            { label: "Rename…", icon: "pencil", onSelect: () => void rename() },
            at().enabled && (at().phase !== "connected" || at().hint !== null) && {
              label: "Try now",
              icon: "refresh-cw",
              onSelect: () => void attempt(at().phase === "connected" ? "Could not set up Claude" : "Could not connect", () => data.retry(at().id)),
            },
            ssh() && "separator",
            ssh() && at().managed && at().phase === "connected" && { label: "Stop Vanish there…", icon: "power", onSelect: () => asking.set("stop") },
            ssh() && { label: "Remove…", icon: "trash-2", destructive: true, onSelect: () => asking.set("remove") },
            !ssh() && at().phase === "failed" && { label: "Forget connection…", icon: "trash-2", destructive: true, onSelect: () => asking.set("remove") },
            wsl() && at().enabled && "separator",
            wsl() && at().enabled && { label: "Remove Vanish from it…", icon: "trash-2", destructive: true, onSelect: () => void uninstall() },
          ]}
        />
      </View>
      <If when={at().enabled ? at().diagnosis : null}>
        {(diagnosis) => (
          <View class="gap-2 pl-7">
            <View class="flex-row flex-wrap items-center gap-x-2 gap-y-1">
              <Icon name="circle-alert" size="xs" tone="destructive" />
              <Text class="text-xs text-destructive-foreground">{diagnosis().headline}</Text>
              <If when={at().retryAt}>{(time) => <Retry at={time()} />}</If>
              <If when={at().attempt > 1}><Text class="text-xs text-muted-foreground">{`Try ${at().attempt}`}</Text></If>
              <Press class={cx("flex-row items-center gap-0.5 rounded-sm hover:opacity-80", focusRing)} expanded={details()} accessibilityLabel={`Details for ${at().label}`} onPress={() => details.set(!details())}>
                <Text class="text-xs text-foreground">Details</Text>
                <Icon name={details() ? "chevron-down" : "chevron-right"} size="xs" />
              </Press>
            </View>
            <If when={details()}><DiagnosisPanel machine={at()} diagnosis={diagnosis()} /></If>
          </View>
        )}
      </If>
      <RemoveDialog machine={at()} open={asking() === "remove"} onClose={() => asking.set(null)} />
      <StopDialog machine={at()} open={asking() === "stop"} onClose={() => asking.set(null)} />
    </View>
  );
}
