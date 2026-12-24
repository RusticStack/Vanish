// Questions any part of the app can ask: `await confirm(...)`, `await prompt(...)`.
import { signal, untracked } from "nsh";
import { AlertDialog, Button, Dialog, Input, useOwnWindow, windowInFront } from "../ui";

/** The window it was asked in. */
interface Asked {
  window: string;
}

interface Confirm extends Asked {
  kind: "confirm";
  title: string;
  description?: string;
  confirmLabel: string;
  /** What not doing it is called, when "Cancel" would not say it. */
  cancelLabel?: string;
  destructive?: boolean;
  done: (answer: boolean) => void;
}

interface Prompt extends Asked {
  kind: "prompt";
  title: string;
  description?: string;
  label: string;
  value?: string;
  /** What no text means, shown in the empty field. Without it the field must be filled. */
  emptyMeans?: string;
  confirmLabel: string;
  done: (answer: string | null) => void;
}

const queue = signal<readonly (Confirm | Prompt)[]>([]);
const push = (question: Confirm | Prompt) => queue.set([...untracked(queue), question]);
const drop = (question: Confirm | Prompt) => queue.set(untracked(queue).filter((item) => item !== question));

export function confirm(options: Omit<Confirm, "kind" | "done" | "window">): Promise<boolean> {
  return new Promise((done) => push({ ...options, kind: "confirm", window: windowInFront(), done }));
}

/** Resolves with the text, or null when the user backed out. */
export function prompt(options: Omit<Prompt, "kind" | "done" | "window">): Promise<string | null> {
  return new Promise((done) => push({ ...options, kind: "prompt", window: windowInFront(), done }));
}

function answer<Q extends Confirm | Prompt>(question: Q, value: Parameters<Q["done"]>[0]) {
  drop(question);
  (question.done as (v: typeof value) => void)(value);
}

function PromptDialog(props: { question: Prompt }) {
  const text = signal(props.question.value ?? "");
  const ready = () => props.question.emptyMeans !== undefined || !!text().trim();
  const submit = () => {
    if (ready()) answer(props.question, text().trim());
  };
  return (
    <Dialog
      open
      size="sm"
      title={props.question.title}
      description={props.question.description}
      onOpenChange={(open) => {
        if (!open) answer(props.question, null);
      }}
      footer={
        <>
          <Button variant="outline" label="Cancel" onPress={() => answer(props.question, null)} />
          <Button label={props.question.confirmLabel} disabled={!ready()} onPress={submit} />
        </>
      }
    >
      <Input accessibilityLabel={props.question.label} placeholder={props.question.emptyMeans ?? props.question.label} value={text()} onChange={text.set} onSubmit={submit} autoFocus />
    </Dialog>
  );
}

/** Shows the oldest open question of its window. Mounted once in each. */
export function DialogHost() {
  const own = useOwnWindow();
  return (
    <Each of={queue().filter((question) => own(question.window)).slice(0, 1)} key={(question) => question}>
      {(question) =>
        question().kind === "confirm" ? (
          <AlertDialog
            open
            title={question().title}
            description={question().description}
            confirmLabel={question().confirmLabel}
            cancelLabel={(question() as Confirm).cancelLabel}
            confirmVariant={(question() as Confirm).destructive ? "destructive" : "default"}
            onConfirm={() => answer(question() as Confirm, true)}
            onCancel={() => answer(question() as Confirm, false)}
          />
        ) : (
          <PromptDialog question={question() as Prompt} />
        )
      }
    </Each>
  );
}
