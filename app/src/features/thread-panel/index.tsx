// The card over the chat's top right: environment, checkout, branch, changes. A
// placeholder for its task, which keeps the export.
import { Text, View } from "nsh";
import { findThread, type ChatRef } from "../../shell/api";

export function ThreadPanel(props: { chat: ChatRef }) {
  return (
    <View class="w-70 gap-2 rounded-2xl border border-border bg-card p-4">
      <Text class="text-sm text-foreground">Current checkout</Text>
      <Text class="text-sm text-muted-foreground">{findThread(props.chat)?.branch ?? "no branch"}</Text>
    </View>
  );
}
