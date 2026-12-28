// Questions before a push, a worktree command or removing the last chat of a worktree.
import { cleanup, Text, View } from "nsh";
import type { WorktreeCommand } from "vanish-native";
import { Button, Dialog, ScrollArea } from "../../ui";
import { closeGitDialog, runNow, type GitDialog, type WorktreeFate } from "./actions";

export function DefaultBranchQuestion(props: { ask: Extract<GitDialog, { kind: "question" }> }) {
  const go = (newBranch: boolean) => {
    const { place, run } = props.ask;
    closeGitDialog();
    void runNow(place, { ...run, newBranch });
  };
  const question = () => props.ask.question;
  return (
    <Dialog
      open
      size="xl"
      title={question().title}
      description={question().text}
      onOpenChange={(open) => {
        if (!open) closeGitDialog();
      }}
      testID="default-branch"
      footer={
        <>
          <Button variant="outline" label="Abort" onPress={closeGitDialog} />
          <Button variant="outline" label={question().go} onPress={() => go(false)} />
          <Button label="Check out feature branch & continue" disabled={!!question().noBranch} onPress={() => go(true)} />
        </>
      }
    >
      <If when={question().noBranch}>{(why) => <Text class="text-xs text-muted-foreground">{why()}</Text>}</If>
    </Dialog>
  );
}

export function UploadQuestion(props: { ask: Extract<GitDialog, { kind: "upload" }> }) {
  const { done } = props.ask;
  const answer = (approved: boolean) => {
    done(approved);
    closeGitDialog();
  };
  cleanup(() => done(false));
  return (
    <Dialog
      open
      size="lg"
      title="Upload Git LFS files here?"
      description="Git LFS may send file contents to this address. Cancel to stop before any commit or push."
      onOpenChange={(open) => {
        if (!open) answer(false);
      }}
      testID="git-upload"
      footer={
        <>
          <Button variant="outline" label="Cancel" onPress={() => answer(false)} />
          <Button label="Allow this push" onPress={() => answer(true)} />
        </>
      }
    >
      <ScrollArea class="max-h-48 rounded-lg border border-border bg-muted" contentClass="px-3 py-2">
        <Text class="font-mono text-sm text-foreground">{props.ask.address}</Text>
      </ScrollArea>
    </Dialog>
  );
}

const when: Record<WorktreeCommand["kind"], string> = {
  create: "Runs when a worktree thread starts, and when its folder is restored",
  remove: "Runs when a thread's worktree is removed",
};

export function ApprovalQuestion(props: { ask: Extract<GitDialog, { kind: "approve" }> }) {
  const answer = (approved: boolean) => {
    const { done } = props.ask;
    closeGitDialog();
    done(approved);
  };
  return (
    <Dialog
      open
      size="xl"
      title="Let this project run its worktree commands?"
      description={`${props.ask.name} sets up worktree threads with its own commands from its project file. They run on this environment's machine with your permissions, outside any agent sandbox. You are asked again whenever their text changes.`}
      onOpenChange={(open) => {
        if (!open) answer(false);
      }}
      testID="approve-commands"
      footer={
        <>
          <Button variant="outline" label="Cancel" onPress={() => answer(false)} />
          <Button label="Approve and continue" onPress={() => answer(true)} />
        </>
      }
    >
      <Each of={props.ask.commands} key={(command) => command.kind}>
        {(command) => (
          <View class="gap-1.5">
            <Text class="text-sm font-medium text-foreground">{when[command().kind]}</Text>
            <ScrollArea class="max-h-48 rounded-lg border border-border bg-muted" contentClass="px-3 py-2">
              <Text class="font-mono text-xs text-foreground">{command().command}</Text>
            </ScrollArea>
          </View>
        )}
      </Each>
    </Dialog>
  );
}

export function LeftWorktreeQuestion(props: { ask: Extract<GitDialog, { kind: "left" }> }) {
  const answer = (fate: WorktreeFate | null) => {
    const { done } = props.ask;
    closeGitDialog();
    done(fate);
  };
  const left = () => props.ask.left;
  return (
    <Dialog
      open
      size="lg"
      title="Delete the worktree too?"
      description={`This thread is the only one linked to this worktree:\n${left().folder}`}
      onOpenChange={(open) => {
        if (!open) answer(null);
      }}
      testID="left-worktree"
      footer={
        <>
          <Button variant="outline" label="Cancel" onPress={() => answer(null)} />
          <Button variant="outline" label="Keep worktree" onPress={() => answer("keep")} />
          <Button variant="destructive" label="Delete worktree" onPress={() => answer("delete")} />
        </>
      }
    >
      <If when={left().lost.length > 0}>
        <View class="gap-1.5">
          <Text class="text-sm font-medium text-foreground">Lost for good if you delete it</Text>
          <ScrollArea class="max-h-48 rounded-lg border border-border bg-muted" contentClass="gap-1 px-3 py-2">
            <Each of={left().lost} key={(line) => line}>
              {(line) => <Text class="text-xs text-foreground">{line()}</Text>}
            </Each>
          </ScrollArea>
        </View>
      </If>
    </Dialog>
  );
}
