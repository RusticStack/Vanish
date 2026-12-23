import { cleanup, Clipboard, signal, Text, View } from "nsh";
import { TextView } from "nsh/base";
import { Button } from "./button";
import { cx } from "./cx";

/** Highlighted code with its language and a copy button. */
export function CodeBlock(props: { code: string; language?: string; title?: string; class?: string }) {
  const copied = signal(false);
  let timer: number | null = null;
  cleanup(() => {
    if (timer !== null) clearTimeout(timer);
  });
  const fenced = () => {
    // A fence longer than any run of backticks in the code.
    const longest = Math.max(2, ...(props.code.match(/`+/g) ?? []).map((run) => run.length));
    const fence = "`".repeat(longest + 1);
    return `${fence}${props.language ?? ""}\n${props.code}\n${fence}`;
  };
  const copy = async () => {
    await Clipboard.writeText(props.code);
    copied.set(true);
    if (timer !== null) clearTimeout(timer);
    timer = setTimeout(() => copied.set(false), 1200);
  };
  return (
    <View class={cx("overflow-hidden rounded-lg border border-border bg-code", props.class)}>
      <View class="min-h-8 flex-row items-center gap-2 border-b border-border pl-3 pr-1">
        <Text class="min-w-0 flex-1 text-xs text-muted-foreground truncate">
          {props.title ?? props.language ?? "text"}
        </Text>
        <Button
          variant="ghost-muted"
          size="icon-xs"
          icon={copied() ? "check" : "copy"}
          accessibilityLabel={copied() ? "Copied" : "Copy code"}
          onPress={() => void copy()}
        />
      </View>
      <TextView
        markdown={fenced()}
        codeBlockLanguageLabel={false}
        codeBlockActions={[]}
        selectable
        classes={{ codeBlock: "bg-transparent px-3 py-2 font-mono text-xs" }}
      />
    </View>
  );
}
