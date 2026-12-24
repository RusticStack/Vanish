import { signal, Text, View } from "nsh";
import { Input } from "../../../ui";

/** A field that saves when it is left or Enter is pressed. A value that is refused stays, with the reason. */
export function DraftInput(props: {
  value: string;
  accessibilityLabel: string;
  placeholder?: string;
  masked?: boolean;
  disabled?: boolean;
  class?: string;
  check?: (value: string) => string | null;
  onCommit: (value: string) => void;
}) {
  // Null while nothing was typed: then the saved value shows, also when it changes elsewhere.
  const typed = signal<string | null>(null);
  const problem = signal<string | null>(null);
  const commit = () => {
    const value = typed()?.trim();
    if (value === undefined) return;
    const reason = props.check?.(value) ?? null;
    problem.set(reason);
    if (reason) return;
    typed.set(null);
    if (value !== props.value) props.onCommit(value);
  };
  return (
    <View class={props.class ?? "w-56 max-w-full gap-1"}>
      <Input
        size="sm"
        accessibilityLabel={props.accessibilityLabel}
        placeholder={props.placeholder}
        masked={props.masked}
        disabled={props.disabled}
        value={typed() ?? props.value}
        invalid={problem() !== null}
        onChange={(value) => {
          typed.set(value);
          problem.set(null);
        }}
        onBlur={commit}
        onSubmit={commit}
        onKeyDown={(key) => {
          if (key !== "escape") return;
          typed.set(null);
          problem.set(null);
        }}
      />
      <If when={problem()}><Text class="text-xs text-destructive-foreground" accessibilityLiveRegion="polite">{problem()}</Text></If>
    </View>
  );
}
