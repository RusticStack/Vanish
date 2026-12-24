// Questions of the ssh program: a password, a passphrase, a one-time code. They can come at any time,
// so the shell shows this over whatever is open.
import { signal, untracked } from "nsh";
import { Button, Dialog, Field, Input } from "../../../ui";
import type { SshPrompt } from "./data";
import { connectionsData } from "./source";

function Question(props: { prompt: SshPrompt }) {
  const data = connectionsData();
  const text = signal("");
  const shown = signal(false);
  const send = () => data.answer(props.prompt.id, untracked(text));
  const cancel = () => data.cancel(props.prompt.id);
  return (
    <Dialog
      open
      size="sm"
      title={`Sign in to ${props.prompt.destination}`}
      description="ssh asks for this. The answer goes to ssh and is not saved."
      onOpenChange={(open) => {
        if (!open) cancel();
      }}
      footer={
        <>
          <Button variant="outline" label="Cancel" onPress={cancel} />
          <Button label="Continue" onPress={send} />
        </>
      }
    >
      <Field label={props.prompt.prompt} error={props.prompt.attempt > 1 ? "The last answer was not accepted. Try again." : undefined}>
        <Input
          accessibilityLabel={props.prompt.prompt}
          masked={props.prompt.masked && !shown()}
          value={text()}
          onChange={text.set}
          onSubmit={send}
          autoFocus
          trailing={props.prompt.masked ? <Button size="icon-micro" variant="ghost-muted" icon={shown() ? "eye-off" : "eye"} accessibilityLabel={shown() ? "Hide what is typed" : "Show what is typed"} onPress={() => shown.set(!shown())} /> : undefined}
        />
      </Field>
    </Dialog>
  );
}

export function SshPrompts() {
  return (
    <Each of={connectionsData().prompts().slice(0, 1)} key={(prompt) => prompt.id}>
      {(prompt) => <Question prompt={prompt()} />}
    </Each>
  );
}
