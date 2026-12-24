// Prompts put aside for later. They are the same in every chat.
import { signal, Text, View } from "nsh";
import { Button as Press } from "nsh/base";
import { Button, cx, focusRing, Icon, onPhone, Popover, ScrollArea } from "../../ui";
import { attempt, shortcutFor } from "../../shell/api";
import type { Composing, Stashed } from "./data";

function age(at: number, now: number): string {
  const minutes = Math.floor((now - at) / 60_000);
  if (minutes < 1) return "now";
  if (minutes < 60) return `${minutes}m`;
  return minutes < 1440 ? `${Math.floor(minutes / 60)}h` : `${Math.floor(minutes / 1440)}d`;
}

const fileCount = (count: number) => (count === 0 ? "" : count === 1 ? "1 file" : `${count} files`);

export function StashButton(props: { data: Composing; onTake: (entry: Stashed) => void; onDrop: (entry: Stashed) => void; onClosed: () => void }) {
  const open = signal(false);
  const entries = () => props.data.stashed();
  const drop = (entry: Stashed) => attempt("Could not delete the prompt", props.data.dropStashed(entry.id).then(() => props.onDrop(entry)));
  return (
    <If when={entries().length > 0}>
      <Popover
        open={open()}
        onOpenChange={(on) => {
          open.set(on);
          if (!on) props.onClosed();
        }}
        placement="top"
        align="start"
        padding="none"
        class={onPhone() ? "p-2" : "w-96 p-1"}
        trigger={
          <Button variant="ghost-muted" size="sm" icon="bookmark" label={String(entries().length)} accessibilityLabel={`Stash, ${entries().length} ${entries().length === 1 ? "prompt" : "prompts"}`} hint="Prompts put aside" keys={shortcutFor("composer.stash")} />
        }
      >
        <Text class="px-2 py-1.5 text-xs font-medium text-muted-foreground">Stash</Text>
        <View style={{ maxHeight: 288 }}>
          <ScrollArea class="shrink">
            <Each of={entries()} key={(entry) => entry.id}>
              {(entry) => (
                <View class="flex-row items-center gap-1 rounded-md hover:bg-accent">
                  <Press
                    class={cx(onPhone() ? "h-12" : "h-9", "min-w-0 flex-1 flex-row items-center gap-2 rounded-md px-2", focusRing)}
                    accessibilityLabel={`Take back: ${entry().snippet || fileCount(entry().files)}`}
                    onPress={() => {
                      open.set(false);
                      props.onTake(entry());
                    }}
                  >
                    <Icon name="file-text" size="sm" />
                    <Text class="min-w-0 flex-1 truncate text-sm text-popover-foreground">{entry().snippet || fileCount(entry().files)}</Text>
                    <If when={entry().snippet && entry().files > 0}><Text class="shrink-0 text-xs text-muted-foreground">{fileCount(entry().files)}</Text></If>
                    <Text class="shrink-0 text-xs text-muted-foreground">{age(entry().at, Date.now())}</Text>
                  </Press>
                  <Button variant="ghost-muted" size="icon-xs" icon="x" accessibilityLabel="Delete from the stash" hint="Delete" onPress={() => void drop(entry())} />
                </View>
              )}
            </Each>
          </ScrollArea>
        </View>
      </Popover>
    </If>
  );
}
