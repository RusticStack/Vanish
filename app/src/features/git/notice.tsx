// Over the composer: the project's folder is on another branch than this chat last ran on.
import { signal, Text, untracked, View } from "nsh";
import { Checkout, Git } from "vanish-native";
import { chatKey, confirm, type ChatRef } from "../../shell/api";
import { Button, Icon, toast, tooltip } from "../../ui";
import { errorText, follow, placeOf } from "./data";

// Closed for good while the app runs, for this chat and these two branches.
const closed = signal<ReadonlySet<string>>(new Set());

export function BranchNotice(props: { chat: ChatRef; /** Something is typed: only then it matters. */ typed: boolean }) {
  const place = () => placeOf(props.chat);
  const state = follow(place, (at) => new Checkout(at));
  const key = () => `${chatKey(props.chat)}:${state().movedFrom}:${state().branch}`;
  const seen = signal<string | null>(null);
  const shown = () => {
    if (!state().movedFrom || closed().has(key())) return false;
    // Once shown it stays until it is solved or closed.
    if (props.typed && untracked(seen) !== key()) seen.set(key());
    return seen() === key();
  };
  const restore = async () => {
    const { movedFrom, uncommitted } = untracked(state);
    const at = untracked(place);
    if (
      uncommitted &&
      !(await confirm({
        title: `Switch to ${movedFrom}?`,
        description: "You have uncommitted changes. They'll carry over to the other branch, or block the switch if they conflict.",
        confirmLabel: "Switch branch",
      }))
    )
      return;
    try {
      await Git.restoreBranch(at);
    } catch (error) {
      toast({ type: "error", title: "Failed to switch checkout", description: errorText(error) });
    }
  };
  return (
    <If when={shown() || (state().switching && seen() !== null)}>
      <View class="mb-2 flex-row items-center gap-2 rounded-lg border border-border bg-card px-3 py-1.5" role="status" testID="branch-notice">
        <Icon name="git-branch" size="sm" tone="info" />
        <Text class="shrink-0 text-sm text-foreground">Branch changed from</Text>
        <View class="min-w-0 shrink" tooltip={tooltip(`This thread last ran on ${state().movedFrom}. Sending will continue on ${state().branch}.`, undefined, "top")}>
          <Text class="truncate rounded-sm bg-foreground/7 px-1 font-mono text-xs text-foreground">{state().movedFrom ?? ""}</Text>
        </View>
        <View class="flex-1" />
        <Button variant="ghost" size="xs" label={state().switching ? "Restoring..." : "Restore branch"} disabled={state().switching} onPress={() => void restore()} />
        <Button variant="ghost-muted" size="icon-xs" icon="x" accessibilityLabel="Dismiss branch change notice" onPress={() => closed.update((all) => new Set(all).add(untracked(key)))} />
      </View>
    </If>
  );
}
