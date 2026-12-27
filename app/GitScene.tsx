// For tests only: the parts of Git that other screens mount, without those screens.
// It lies beside nsh.json because NSH takes the folder of the opened file as the app, with its theme and assets.
import "./src/shell/start";
import "./src/ui/fonts";
import "./src/shell/provide";
import { mount, signal, Text, View } from "nsh";
import { DialogHost } from "./src/shell/dialogs";
import { approveWorktreeCommands, askAboutWorktree, BaseBranchPicker, BranchNotice, GitHost, GitSection, WorkspacePicker } from "./src/shell/git";
import { Button, Input, Toaster } from "./src/ui";

const flaky = { server: "local", thread: "flaky" };
const queue = { server: "local", thread: "queue" };

function Scene() {
  const typed = signal("");
  const said = signal("");
  const base = signal<string | null>(null);
  return (
    <View class="flex-1 items-center gap-4 bg-background p-10 text-foreground">
      <View class="w-140 gap-4">
        <BranchNotice chat={flaky} typed={typed() !== ""} />
        <Input accessibilityLabel="Message" placeholder="Message" value={typed()} onChange={typed.set} />
        <View class="w-66 gap-1 rounded-xl border border-border bg-card p-2">
          <WorkspacePicker chat={queue} server="local" projectId="harbor" layout="panel" />
          <WorkspacePicker chat={null} server="local" projectId="harbor" layout="panel" />
        </View>
        <View class="w-70 rounded-2xl border border-border bg-card p-2">
          <GitSection chat={null} server="local" projectId="harbor" />
        </View>
        <View class="flex-row gap-2">
          <Button variant="outline" size="sm" label="Send" onPress={() => void approveWorktreeCommands("local", "harbor").then((may) => said.set(may ? "Sent" : "Not sent"))} />
          <Button variant="outline" size="sm" label="Delete chat" onPress={() => void askAboutWorktree(queue).then((after) => (after ? after().then(() => said.set("Deleted")) : said.set("Still there")))} />
          <BaseBranchPicker server="local" projectId="harbor" value={base()} onChange={base.set} />
        </View>
        <Text class="text-sm text-muted-foreground">{said()}</Text>
      </View>
      <GitHost />
      <DialogHost />
      <Toaster />
    </View>
  );
}

mount(Scene);
