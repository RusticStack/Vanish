// A key or password for the agent's commands, typed by the user and kept out of the message.
import { effect, signal, Text, untracked, View } from "nsh";
import { Button, Dialog, Input } from "../../ui";

const NAME = /^[A-Za-z_][A-Za-z0-9_]{0,63}$/;

/** A key that was pasted into the message, and the whole text it came as. */
export interface PastedKey {
  name: string;
  value: string;
  text: string;
}

/** `onAdd` stores it and resolves to why that failed. A pasted key is named here, or goes into the message after all. */
export function AddSecretDialog(props: { secret: PastedKey | "new" | null; onAdd: (name: string, value: string) => Promise<string | null>; onPlain: (text: string) => void; onClose: () => void }) {
  const name = signal("");
  const value = signal("");
  const shown = signal(false);
  const saving = signal(false);
  const problem = signal<string | null>(null);
  const pasted = () => (props.secret === "new" ? null : props.secret);
  effect(() => {
    const key = pasted();
    if (!key) return;
    untracked(() => {
      name.set(key.name);
      value.set(key.value);
    });
  });
  const close = () => {
    name.set("");
    value.set("");
    shown.set(false);
    problem.set(null);
    props.onClose();
  };
  const ready = () => name() !== "" && value().trim() !== "" && !saving();
  const add = async () => {
    if (!ready()) return;
    if (!NAME.test(name())) {
      problem.set("Use letters, digits and underscores, starting with a letter or underscore.");
      return;
    }
    saving.set(true);
    const failure = await props.onAdd(name(), value().trim());
    saving.set(false);
    if (failure === null) close();
    else problem.set(failure);
  };
  return (
    <Dialog
      open={props.secret !== null}
      title={pasted() ? "Keep the key out of the chat?" : "Add a secret"}
      onOpenChange={(open) => {
        if (!open) close();
      }}
      footer={
        <>
          <If when={pasted()}>
            <Button
              variant="ghost"
              label="Paste as text"
              hint="The full key stands in your message and stays in the chat."
              onPress={() => {
                const { text } = pasted()!;
                close();
                props.onPlain(text);
              }}
            />
          </If>
          <Button variant="outline" label="Cancel" onPress={close} />
          <Button label="Add to message" loading={saving()} disabled={!ready()} onPress={() => void add()} />
        </>
      }
    >
      <View class="gap-3">
        <Text class="text-sm text-muted-foreground">{`${pasted() ? "What you pasted looks like a key. Added this way, it" : "It"} stays out of the chat, in a private file this agent's commands can read for 24 hours.`}</Text>
        <View class="gap-1">
          <Text class="text-xs font-medium text-muted-foreground">Name</Text>
          <Input accessibilityLabel="Name" placeholder="API_KEY" value={name()} autoFocus onChange={(text) => (name.set(text.trim()), problem.set(null))} onSubmit={() => void add()} />
        </View>
        <View class="gap-1">
          <Text class="text-xs font-medium text-muted-foreground">Value</Text>
          <Input
            accessibilityLabel="Value"
            placeholder="Paste the secret"
            masked={!shown()}
            value={value()}
            onChange={value.set}
            onSubmit={() => void add()}
            trailing={<Button variant="ghost-muted" size="icon-xs" icon={shown() ? "eye-off" : "eye"} accessibilityLabel={shown() ? "Hide the value" : "Show the value"} onPress={() => shown.update((on) => !on)} />}
          />
        </View>
        <If when={problem()}>
          <Text class="text-xs text-destructive-foreground" role="alert">
            {problem()}
          </Text>
        </If>
      </View>
    </Dialog>
  );
}
