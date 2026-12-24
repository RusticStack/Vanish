// Environment variables of an account's program: keys, addresses, anything it reads.
import { computed, signal, Text, untracked, View } from "nsh";
import { Button, Icon, Input, SettingsRow } from "../../../ui";
import type { Account, EnvironmentVariable } from "./data";
import { attempt, Section } from "./parts";
import { accountsData } from "./source";

const NAME = /^[a-zA-Z_][a-zA-Z0-9_]*$/;
const looksSecret = (name: string) => /(KEY|TOKEN|SECRET|PASSWORD)/i.test(name);

function nameProblem(name: string, others: readonly string[]) {
  if (!name) return "Enter a name.";
  if (!NAME.test(name)) return "Use letters, digits and _, and do not start with a digit.";
  return others.includes(name) ? `${name} is set already.` : null;
}

function Editor(props: { variable: EnvironmentVariable | null; others: readonly string[]; onSave: (variable: EnvironmentVariable) => Promise<boolean>; onClose: () => void }) {
  const name = signal(props.variable?.name ?? "");
  const value = signal(props.variable?.sensitive ? "" : (props.variable?.value ?? ""));
  // Follows the name until the owner decides.
  const chosen = signal<boolean | null>(props.variable?.sensitive ?? null);
  const sensitive = () => chosen() ?? looksSecret(name());
  const tried = signal(false);
  const saving = signal(false);
  const problem = () => nameProblem(name().trim(), props.others);
  const save = async () => {
    tried.set(true);
    if (problem() || untracked(saving)) return;
    saving.set(true);
    const done = await props.onSave({ name: name().trim(), value: value(), sensitive: sensitive() });
    saving.set(false);
    if (done) props.onClose();
  };
  return (
    <View class="gap-2 border-t border-border px-4 py-3 first:border-t-0">
      <View class="flex-row flex-wrap items-center gap-2">
        <Input class="min-w-40 flex-1" size="sm" accessibilityLabel="Name" placeholder="ANTHROPIC_API_KEY" value={name()} onChange={name.set} onSubmit={() => void save()} disabled={props.variable !== null} invalid={tried() && problem() !== null} autoFocus={props.variable === null} />
        <Input class="min-w-40 flex-1" size="sm" accessibilityLabel="Value" placeholder={props.variable?.sensitive ? "Saved. Type to replace it" : "Value"} masked={sensitive()} value={value()} onChange={value.set} onSubmit={() => void save()} autoFocus={props.variable !== null} />
        <Button size="icon-sm" variant="ghost-muted" icon={sensitive() ? "lock" : "lock-open"} selected={sensitive()} accessibilityLabel="Sensitive" hint={sensitive() ? "Sensitive: kept apart and never shown again" : "Plain text"} onPress={() => chosen.set(!sensitive())} />
      </View>
      <If when={tried() && problem()}><Text class="text-xs text-destructive-foreground" accessibilityLiveRegion="polite">{problem()}</Text></If>
      <View class="flex-row justify-end gap-2">
        <Button size="sm" variant="outline" label="Cancel" onPress={props.onClose} />
        <Button size="sm" label="Save" loading={saving()} onPress={() => void save()} />
      </View>
    </View>
  );
}

export function Variables(props: { server: string; account: Account }) {
  const data = accountsData();
  /** The name being edited, "" for a new one. */
  const editing = signal<string | null>(null);
  const list = () => props.account.environment;
  const none = computed(() => list().length === 0 && editing() !== "");
  const save = (environment: readonly EnvironmentVariable[]) => attempt("Could not save the variable", () => data.change(props.server, props.account.id, { environment }));
  const put = (variable: EnvironmentVariable) => {
    const rest = untracked(list);
    return save(rest.some((item) => item.name === variable.name) ? rest.map((item) => (item.name === variable.name ? variable : item)) : [...rest, variable]);
  };
  return (
    <Section
      title="Environment"
      description="API keys, addresses and other settings the program reads. A running chat gets a change with its next start."
      actions={editing() === "" ? undefined : <Button size="sm" variant="ghost-muted" icon="plus" label="Add variable" onPress={() => editing.set("")} />}
    >
      <If when={none()}><SettingsRow title="No variables" description="The program starts with the ones of this computer." /></If>
      <Each of={list()} key={(variable) => variable.name}>
        {(variable) => (
          <If
            when={editing() === variable().name}
            else={
              <View class="min-h-11 flex-row items-center gap-2 border-t border-border px-4 py-1.5 first:border-t-0">
                <If when={variable().sensitive}><Icon name="lock" size="sm" /></If>
                <Text class="min-w-0 max-w-[50%] shrink font-mono text-xs text-foreground truncate">{variable().name}</Text>
                <Text class="min-w-0 flex-1 font-mono text-xs text-muted-foreground truncate">{variable().sensitive ? "Saved, not shown" : variable().value || "(empty)"}</Text>
                <Button size="icon-xs" variant="ghost-muted" icon="pencil" accessibilityLabel={`Edit ${variable().name}`} hint="Edit" onPress={() => editing.set(variable().name)} />
                <Button size="icon-xs" variant="ghost-destructive" icon="x" accessibilityLabel={`Remove ${variable().name}`} hint="Remove" onPress={() => void save(untracked(list).filter((item) => item.name !== variable().name))} />
              </View>
            }
          >
            <Editor variable={variable()} others={[]} onSave={put} onClose={() => editing.set(null)} />
          </If>
        )}
      </Each>
      <If when={editing() === ""}>
        <Editor variable={null} others={list().map((item) => item.name)} onSave={put} onClose={() => editing.set(null)} />
      </If>
      <Text class="px-4 py-2 text-xs text-muted-foreground">Sensitive values are kept apart on the server and are never sent back to the app.</Text>
    </Section>
  );
}
