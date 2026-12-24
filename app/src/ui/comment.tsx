import { signal, Text, View, type JSX } from "nsh";
import { Button } from "./button";
import { focusKeys } from "./focus-keys";
import { Icon } from "./icon";
import { Input } from "./input";
import { Kbd } from "./kbd";

/** Writes a comment on lines of a file or a diff. */
export function CommentForm(props: {
  /** "+12", "12 to 18". */
  range: string;
  onCancel: () => void;
  /** Takes the lines without a comment. */
  onQuote: () => void;
  onSubmit: (text: string) => void;
}) {
  const text = signal("");
  const submit = () => {
    if (text().trim()) props.onSubmit(text().trim());
  };
  const keys = focusKeys({ "mod+enter": submit, escape: () => props.onCancel() });
  return (
    <View class="gap-2 border-l-2 border-primary/55 bg-card px-3 py-2" role="form" accessibilityLabel={`Comment on lines ${props.range}`} {...keys}>
      <Input
        multiline
        autoFocus
        accessibilityLabel={`Comment on lines ${props.range}`}
        placeholder="Add a comment…"
        value={text()}
        onChange={text.set}
      />
      <View class="flex-row flex-wrap items-center gap-1">
        <View class="flex-1 flex-row items-center gap-1.5">
          <Kbd keys="mod+enter" />
          <Text class="text-2xs text-muted-foreground">to add</Text>
        </View>
        <Button variant="ghost-muted" size="xs" label="Cancel" onPress={() => props.onCancel()} />
        <Button variant="outline" size="xs" icon="quote" label="Quote" hint="Add only the lines to your message" onPress={() => props.onQuote()} />
        <Button size="xs" label="Comment" disabled={text().trim() === ""} onPress={submit} />
      </View>
    </View>
  );
}

/** A comment that waits in the composer, under its lines. */
export function CommentCard(props: { text: string; range: string; onDelete: () => void; children?: JSX.Element }) {
  return (
    <View class="group flex-row items-start gap-2 border-l-2 border-primary/55 bg-primary/5 px-3 py-2" role="article" accessibilityLabel={`Comment on lines ${props.range}`}>
      <View class="pt-0.5">
        <Icon name="message-circle" size="sm" tone="muted" />
      </View>
      <Text class="min-w-0 flex-1 text-sm text-foreground" selectable>
        {props.text}
      </Text>
      <Button variant="ghost-destructive" size="icon-micro" icon="trash-2" accessibilityLabel="Delete comment" hint="Delete comment" onPress={() => props.onDelete()} />
    </View>
  );
}
