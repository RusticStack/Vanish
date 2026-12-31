// Naming a computer and trying whether it can be reached.
import { cleanup, effect, lifecycle, network, signal, Text, untracked, View, type InputRef } from "nsh";
import { Computers, type ComputerProblem, type ComputerSearch } from "vanish-native";
import { Button, cx, Field, Icon, Input, ListRow, Spinner } from "../../ui";
import { explain, steps } from "./computers";

type Try = { host: string; port: string } & ({ state: "asking" } | { state: "failed"; problem: ComputerProblem; said?: string | null });

function Steps(props: { attempt: Try }) {
  const attempt = () => props.attempt;
  const words = () => {
    const now = attempt();
    return now.state === "failed" ? explain(now, now.host, now.port) : null;
  };
  return (
    <View class="gap-4 rounded-2xl border border-border bg-card p-4" accessibilityLiveRegion="polite">
      <If when={words()?.step !== -1}>
        <View class="gap-2.5">
          <Each of={steps} key={(step) => step}>
            {(step, index) => {
              const at = () => words()?.step ?? 0;
              const passed = () => attempt().state === "failed" && index() < at();
              const failed = () => attempt().state === "failed" && index() === at();
              return (
                <View class="min-h-6 flex-row items-center gap-3">
                  <View class="size-5 items-center justify-center">
                    <If when={passed()}><Icon name="circle-check" tone="success" /></If>
                    <If when={failed()}><Icon name="circle-x" tone="destructive" /></If>
                    <If when={attempt().state === "asking"}><Spinner size="sm" tone="muted" /></If>
                    <If when={attempt().state === "failed" && index() > at()}><View class="size-2 rounded-full bg-input" /></If>
                  </View>
                  <Text class={cx("text-sm", passed() || failed() ? "text-foreground" : "text-muted-foreground")}>{step()}</Text>
                </View>
              );
            }}
          </Each>
        </View>
      </If>
      <If when={words()}>
        {(said) => (
          <View class="gap-1" role="alert">
            <Text class="text-base font-medium text-foreground">{said().title}</Text>
            <Text class="text-sm text-muted-foreground">{said().advice}</Text>
          </View>
        )}
      </If>
    </View>
  );
}

/** A computer that answered, before it is saved. */
export interface Reached {
  host: string;
  port: string;
  name: string;
  environmentId: string | null;
}

function Nearby(props: { choose: (computer: Reached) => void }) {
  const search = signal<ComputerSearch>({ way: "open", looking: true, found: [] });
  const attempt = signal(0);
  effect(() => {
    attempt();
    if (lifecycle() === "background") return;
    if (!network().online) return search.set({ way: "noNetwork", looking: false, found: [] });
    let active = true;
    search.set({ way: "open", looking: true, found: [] });
    const stop = Computers.discover((next) => {
      if (active) search.set(next);
    });
    cleanup(() => {
      active = false;
      stop();
    });
  });
  const heading = () => {
    const { way, looking, found } = search();
    if (way === "noNetwork") return "This phone is offline";
    if (way === "tailscaleOff") return "Turn on Tailscale on this phone";
    if (found.length) return "Found on Tailscale";
    return looking ? "Looking on Tailscale…" : "No new computers found";
  };
  return (
    <View class="gap-2">
      <View class="min-h-10 flex-row items-center gap-2">
        <Text class="min-w-0 flex-1 text-base font-medium text-foreground" accessibilityLiveRegion="polite">{heading()}</Text>
        <Button size="sm" variant="ghost" label="Look again" icon="refresh-cw" onPress={() => attempt.update((n) => n + 1)} />
      </View>
      <If when={search().found.length > 0} else={
        <Text class="text-sm text-muted-foreground">
          {search().way === "open" ? "Open Vanish on your computer or refresh Environments there. You can also enter its Tailscale name below." :
            search().way === "noNetwork" ? "Connect to Wi-Fi or mobile data to find your computers." : "Use the same Tailscale account on both devices, then come back here."}
        </Text>
      }>
        <View class="rounded-2xl border border-border bg-card p-1">
          <Each of={search().found} key={(pc) => pc.environmentId}>
            {(pc) => (
              <ListRow icon="monitor" title={pc().name} subtitle={pc().port === String(Computers.usualPort()) ? pc().host : `${pc().host} · port ${pc().port}`}
                accessibilityLabel={`Connect to ${pc().name}`} trailing={<Icon name="chevron-right" tone="muted" />}
                onPress={() => props.choose(pc())} />
            )}
          </Each>
        </View>
      </If>
    </View>
  );
}

export function ComputerForm(props: { host?: string; port?: string; label?: string; submitLabel: string; onReached: (computer: Reached) => void | Promise<void> }) {
  const usual = String(Computers.usualPort());
  const host = signal(props.host ?? "");
  const port = signal(props.port ?? usual);
  const label = signal(props.label ?? "");
  const attempt = signal<Try | null>(null);
  let portField: InputRef | null = null;
  // An answer counts only for what is still typed.
  let round = 0;
  const choose = (computer: Reached) => {
    round += 1;
    attempt.set(null);
    void props.onReached({ ...computer, name: untracked(label).trim() || computer.name });
  };
  const typed = (value: typeof host) => (text: string) => {
    round += 1;
    value.set(text);
    attempt.set(null);
  };
  const submit = async () => {
    const asked = { host: untracked(host).trim(), port: untracked(port).trim() || usual };
    if (!asked.host || untracked(attempt)?.state === "asking") return;
    const mine = ++round;
    attempt.set({ ...asked, state: "asking" });
    const answer = await Computers.ask(asked.host, asked.port);
    if (mine !== round) return;
    if (answer.problem) return attempt.set({ ...asked, state: "failed", problem: answer.problem, said: answer.said });
    attempt.set(null);
    await props.onReached({ ...asked, name: untracked(label).trim() || answer.name || asked.host, environmentId: answer.environmentId ?? null });
  };
  return (
    <View class="gap-4">
      <If when={!props.host && !host().trim()}><Nearby choose={choose} /></If>
      <View class="flex-row gap-3">
        <Field label="Computer" class="min-w-0 flex-1">
          <Input accessibilityLabel="Computer" placeholder="studio-pc" value={host()} onChange={typed(host)} onSubmit={() => (untracked(host).trim() ? void submit() : portField?.focus())} testID="computer" />
        </Field>
        <Field label="Port" class="w-24">
          <Input accessibilityLabel="Port" ref={(ref) => (portField = ref)} value={port()} onChange={typed(port)} onSubmit={() => void submit()} testID="port" />
        </Field>
      </View>
      <If when={props.label !== undefined}>
        <Field label="Shown as">
          <Input accessibilityLabel="Shown as" placeholder="Its own name" value={label()} onChange={label.set} onSubmit={() => void submit()} />
        </Field>
      </If>
      <If when={attempt()}>{(now) => <Steps attempt={now()} />}</If>
      <Button
        label={attempt()?.state === "asking" ? "Trying…" : attempt()?.state === "failed" ? "Try again" : props.submitLabel}
        loading={attempt()?.state === "asking"}
        disabled={!host().trim()}
        onPress={() => void submit()}
      />
    </View>
  );
}
