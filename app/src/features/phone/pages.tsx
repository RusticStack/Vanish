// The phone's own settings pages: its computers, and what it tells while the app is closed.
import { signal, Text, View } from "nsh";
import { Computers, type Computer } from "vanish-native";
import { attempt, confirm } from "../../shell/api";
import { Button, cx, Dialog, Menu, ScrollArea } from "../../ui";
import { computers } from "./computers";
import { ComputerForm, type Reached } from "./form";
import { NoticeSettings } from "./notices";
import { inSample } from "./sample";

export function NoticesPage() {
  if (inSample) return <Text class="p-5 text-base text-muted-foreground">The sample stays on this phone. Connect a computer to get notifications when an agent needs you.</Text>;
  return (
    <ScrollArea contentClass="px-4 pb-10 pt-5">
      <NoticeSettings />
    </ScrollArea>
  );
}

const dots = { connected: "bg-success", connecting: "bg-info", reconnecting: "bg-warning", failed: "bg-destructive" };
const phases = { connected: "Connected", connecting: "Connecting…", reconnecting: "Connecting again…", failed: "Not connected" };

/** Adds a computer, or with `computer` changes one. */
function ComputerDialog(props: { computer: Computer | null; onClose: () => void }) {
  const [host = "", port] = props.computer ? split(props.computer.address) : [];
  const save = (found: Reached) =>
    attempt("The computer was not saved", (async () => {
      if (props.computer) Computers.edit(props.computer.id, found.host, found.port, found.name, found.environmentId);
      else Computers.add(found.host, found.port, found.name, found.environmentId);
      props.onClose();
    })()).then(() => undefined);
  return (
    <Dialog open title={props.computer ? `Change ${props.computer.label}` : "Add a computer"} description="Its name or address in Tailscale. Vanish has to run there." onOpenChange={(open) => !open && props.onClose()}>
      <ComputerForm host={host} port={port} label={props.computer?.label ?? ""} submitLabel={props.computer ? "Save" : "Connect"} onReached={save} />
    </Dialog>
  );
}

function split(address: string): [string, string | undefined] {
  const at = address.lastIndexOf(":");
  return at > 0 ? [address.slice(0, at), address.slice(at + 1)] : [address, undefined];
}

function Row(props: { computer: Computer; onEdit: () => void }) {
  const remove = async () => {
    const sure = await confirm({ title: `Remove ${props.computer.label}?`, description: "Its chats leave this phone. They stay on the computer. To send any waiting changes, reconnect to the original computer first.", confirmLabel: "Remove", destructive: true });
    if (sure) void attempt("The computer was not removed", (async () => Computers.remove(props.computer.id))());
  };
  const away = () => props.computer.phase === "failed" || props.computer.phase === "reconnecting";
  return (
    <View class="gap-3 border-t border-border py-3 pl-4 pr-2 first:border-t-0">
      <View class="flex-row items-center gap-3">
        <View class={cx("size-2.5 shrink-0 rounded-full", dots[props.computer.phase])} />
        <View class="min-w-0 flex-1">
          <Text class="truncate text-base font-medium text-foreground">{props.computer.label}</Text>
          <Text class="truncate text-sm text-muted-foreground">{`${phases[props.computer.phase]} · ${props.computer.address}`}</Text>
        </View>
        <Menu
          trigger={<Button variant="ghost" size="icon" icon="ellipsis" accessibilityLabel={`Actions for ${props.computer.label}`} />}
          items={[
            { label: "Connect again", icon: "refresh-cw", onSelect: () => Computers.retry(props.computer.id) },
            { label: "Change…", icon: "pencil", onSelect: props.onEdit },
            { label: "Remove…", icon: "trash-2", destructive: true, onSelect: () => void remove() },
          ]}
        />
      </View>
      <If when={away() ? props.computer.problem : null}>
        {(problem) => (
          <View class="flex-row items-center gap-3 pl-5.5 pr-2">
            <Text class="min-w-0 flex-1 text-sm text-warning-foreground">{problem()}</Text>
            <Button size="sm" variant="outline" label="Try again" onPress={() => Computers.retry(props.computer.id)} />
          </View>
        )}
      </If>
    </View>
  );
}

export function ComputersPage() {
  if (inSample) return <Text class="p-5 text-base text-muted-foreground">These projects and chats are examples. Exit the sample to connect your computer over Tailscale.</Text>;
  const asked = signal<{ computer: Computer | null } | null>(null);
  return (
    <ScrollArea contentClass="gap-4 px-4 pb-10 pt-5">
      <View class="overflow-hidden rounded-2xl border border-border bg-card">
        <Each of={computers().computers} key={(computer) => computer.id}>
          {(computer) => <Row computer={computer()} onEdit={() => asked.set({ computer: computer() })} />}
        </Each>
      </View>
      <Button variant="outline" icon="plus" label="Add a computer" onPress={() => asked.set({ computer: null })} />
      <Text class="px-1 text-sm text-muted-foreground">Vanish reaches your computers only through Tailscale. Nothing goes over another server.</Text>
      <If when={asked()}>{(open) => <ComputerDialog computer={open().computer} onClose={() => asked.set(null)} />}</If>
    </ScrollArea>
  );
}
