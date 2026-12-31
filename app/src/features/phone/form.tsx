// Naming a computer and trying whether it can be reached.
import { signal, Text, untracked, View, type InputRef } from "nsh";
import { Computers, type ComputerProblem } from "vanish-native";
import { Button, cx, Field, Icon, Input, Spinner } from "../../ui";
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

export function ComputerForm(props: { host?: string; port?: string; label?: string; submitLabel: string; onReached: (computer: Reached) => void | Promise<void> }) {
  const usual = String(Computers.usualPort());
  const host = signal(props.host ?? "");
  const port = signal(props.port ?? usual);
  const label = signal(props.label ?? "");
  const attempt = signal<Try | null>(null);
  let portField: InputRef | null = null;
  // An answer counts only for what is still typed.
  let round = 0;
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
