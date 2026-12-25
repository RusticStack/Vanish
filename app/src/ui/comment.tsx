import { signal, Text, View, type Signal } from "nsh";
import { Button } from "./button";
import { focusKeys } from "./focus-keys";
import { Icon } from "./icon";
import { Input } from "./input";
import { Kbd } from "./kbd";

const count = new Intl.NumberFormat("en-US");

/** Writes a comment on lines of a file or a diff. */
export function CommentForm(props: {
  /** "+12", "12 to 18". */
  range: string;
  /** Holds what is written while its lines are out of view. */
  text?: Signal<string>;
  /** The longest comment a message can carry. */
  limit: number;
  /** Its lines are more than a message can carry. */
  tooMany: boolean;
  onCancel: () => void;
  /** Takes the lines without a comment. */
  onQuote: () => void;
  onSubmit: (text: string) => void;
}) {
  const text = props.text ?? signal("");
  const problem = () => {
    if (props.tooMany) return "These are more lines than a message can carry. Select fewer.";
    const { length } = text().trim();
    return length > props.limit ? `A comment has at most ${count.format(props.limit)} characters. This one has ${count.format(length)}.` : null;
  };
  const submit = () => {
    if (text().trim() && !problem()) props.onSubmit(text().trim());
  };
  const keys = focusKeys({ "mod+enter": submit, escape: () => props.onCancel() });
  return (
    <View class="gap-2 border-l-2 border-primary/55 bg-card px-3 py-2 font-sans" role="group" accessibilityLabel="New comment" {...keys}>
      <Input
        multiline        autoFocus
        accessibilityLabel={`Comment on lines ${props.range}`}
        placeholder="Add a comment…"
        value={text()}
        invalid={problem() !== null}
        onChange={text.set}
      />
      <If when={problem()}>{(words) => <Text class="text-xs text-destructive-foreground" accessibilityLiveRegion="polite">{words()}</Text>}</If>
      <View class="flex-row flex-wrap items-center gap-1">
        <View class="flex-1 flex-row items-center gap-1.5">
          <Kbd keys="mod+enter" />
          <Text class="text-2xs text-muted-foreground">to add</Text>
        </View>
        <Button variant="ghost-muted" size="xs" label="Cancel" onPress={() => props.onCancel()} />
        <Button variant="outline" size="xs" icon="quote" label="Quote" hint="Add only the lines to your message" disabled={props.tooMany} onPress={() => props.onQuote()} />
        <Button size="xs" label="Comment" disabled={text().trim() === "" || problem() !== null} onPress={submit} />
      </View>
    </View>
  );
}

/** A comment that waits in the composer, under its lines. */
export function CommentCard(props: { text: string; range: string; onDelete: () => void }) {
  return (
    <View class="group flex-row items-start gap-2 border-l-2 border-primary/55 bg-primary/5 px-3 py-2 font-sans" role="group" accessibilityLabel={`Comment on lines ${props.range}`}>
      <View class="pt-0.5">
        <Icon name="message-circle" size="sm" tone="muted" />
      </View>
      <View class="min-w-0 flex-1" selectable>
        <Text class="font-sans text-sm text-foreground">{props.text}</Text>
      </View>
      <Button variant="ghost-muted" size="icon-micro" icon="trash-2" class="opacity-0 group-hover:opacity-100 focus-visible:opacity-100" accessibilityLabel="Delete comment" hint="Delete comment" onPress={() => props.onDelete()} />
    </View>
  );
}
