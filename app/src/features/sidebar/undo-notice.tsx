// The way back from the last settle, snooze, unpin, archive or discard, in the sidebar's last row.
import { keymap, Text, View } from "nsh";
import { shortcutFor } from "../../shell/api";
import { Button, onPhone } from "../../ui";
import { lastUndo, undo } from "./undo";

export function UndoNotice() {
  const keys = () => (onPhone() ? null : shortcutFor("thread.undo"));
  return (
    <If when={lastUndo()}>
      {(last) => (
        <View class="min-w-0 flex-1 pl-1">
          <View class="min-w-0 flex-row items-center gap-1">
            <Text class="min-w-0 shrink truncate text-2xs text-sidebar-muted-foreground" accessibilityLiveRegion="polite" accessibilityLabel={`${last().past} ${last().count === 1 ? "1 thread" : `${last().count} threads`}`}>
              {last().count === 1 ? `${last().past},` : `${last().past} ${last().count},`}
            </Text>
            <Button variant="link" size="xs" label={keys() ? `${keymap.label(keys()!)} to undo` : "undo"} accessibilityLabel="Undo" onPress={() => void undo()} />
          </View>
          <If when={last().unwatched}>
            <Text class="truncate text-2xs text-sidebar-muted-foreground" accessibilityLiveRegion="polite">
              {last().count === 1 ? "Stopped watching its PR" : "Stopped watching PRs"}
            </Text>
          </If>
        </View>
      )}
    </If>
  );
}
