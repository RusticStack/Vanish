// A plan the agent proposes, on a card. It is accepted or changed in the message field.
import { signal, Text, View } from "nsh";
import type { ChatPlan } from "vanish-native";
import { attempt, saveAs, shareAs } from "../../shell/api";
import { copyReference } from "../../shell/copy";
import { folderNow, workspaceOf } from "../../shell/files";
import { Button, Dialog, Field, Input, Menu, onPhone, toast, type MenuEntry } from "../../ui";
import { Markdown } from "./markdown";
import { once, type ChatView } from "./view";

const FOLDED = 416;

/** Windows keeps these names for devices, also with an ending. */
const devices = /^(con|prn|aux|nul|(com|lpt)[1-9¹²³])$/;

/** A file name made of the plan's title. */
export function planFile(title: string) {
  const words = title
    .normalize("NFKD")
    .toLowerCase()
    .replace(/[\p{M}\p{Cf}`'".,!?()[\]{}]+/gu, "")
    .replace(/[^\p{L}\p{N}]+/gu, "-")
    .replace(/^-+/, "")
    .slice(0, 80)
    .replace(/-+$/, "");
  return `${devices.test(words) ? `${words}-plan` : words || "plan"}.md`;
}

/** Where plans went last, by the folder they went to. */
const lastPaths = new Map<string, string>();

function SaveDialog(props: { view: ChatView; plan: ChatPlan; folder: string; onClose: () => void }) {
  const path = signal(lastPaths.get(once(() => props.folder)) ?? planFile(once(() => props.plan.title)));
  const saving = signal(false);
  const save = async () => {
    if (once(saving)) return;
    const wanted = once(path).trim();
    if (!wanted) {
      toast({ type: "warning", title: "Enter a workspace path" });
      return;
    }
    saving.set(true);
    let saved = "";
    const done = await attempt("Could not save plan", props.view.feed.saveText(props.plan.id, wanted, true).then((at) => (saved = at)));
    saving.set(false);
    if (!done) return;
    lastPaths.set(props.folder, wanted);
    toast({ type: "success", title: "Plan saved to workspace", description: saved });
    props.onClose();
  };
  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open && !saving()) props.onClose();
      }}
      title="Save plan to workspace"
      description={`Enter a path relative to ${props.folder}.`}
      footer={
        <>
          <Button variant="outline" size="sm" label="Cancel" disabled={saving()} onPress={props.onClose} />
          <Button size="sm" label={saving() ? "Saving..." : "Save"} disabled={saving()} onPress={() => void save()} />
        </>
      }
    >
      <Field label="Workspace path">
        <Input value={path()} onChange={path.set} disabled={saving()} autoFocus onSubmit={() => void save()} accessibilityLabel="Workspace path" />
      </Field>
    </Dialog>
  );
}

export function Plan(props: { view: ChatView; plan: ChatPlan }) {
  const open = () => props.view.kept(`plan:${props.plan.id}`, false);
  const cut = () => props.plan.foldable && !open()();
  const folder = () => (props.view.chat ? folderNow(workspaceOf(props.view.chat)).path : null);
  /** The folder it is saved in, while that is asked. */
  const saving = signal<string | null>(null);
  const write = (path: string) => props.view.feed.saveText(props.plan.id, path, false);
  const items = (): MenuEntry[] => [
    { label: "Copy to clipboard", icon: "copy", onSelect: () => void copyReference(props.view.feed.text(props.plan.id) ?? "", "Plan") },
    { label: "Download as markdown", icon: "download", onSelect: () => void attempt("Could not save plan", saveAs(planFile(props.plan.title), write)) },
    onPhone() && { label: "Share", icon: "share-2", onSelect: () => void attempt("Could not share plan", shareAs(planFile(props.plan.title), write)) },
    { label: "Save to workspace", icon: "folder", disabled: !props.view.chat, onSelect: () => {
      const at = once(folder);
      if (at) saving.set(at);
      else toast({ type: "error", title: "Workspace path is unavailable", description: "This thread does not have a workspace path to save into." });
    } },
  ];
  return (
    <View class="group w-full px-1 py-0.5" role="group" accessibilityLabel="Plan">
      <View class="gap-4 rounded-2xl border border-border bg-card p-5">
        <View class="select-none flex-row items-center gap-3">
          <View class="rounded-sm bg-secondary px-1.5 py-px">
            <Text class="text-xs font-medium text-secondary-foreground">Plan</Text>
          </View>
          <Text class="min-w-0 flex-1 truncate text-sm font-medium text-foreground" role="header">
            {props.plan.title}
          </Text>
          <Menu align="end" trigger={<Button variant="outline" size="icon-xs" icon="ellipsis" accessibilityLabel="Plan actions" />} items={items()} />
        </View>
        <View class="overflow-hidden" style={{ maxHeight: cut() ? FOLDED : undefined }}>
          <View class="shrink-0">
            <Markdown view={props.view} text={props.plan.text} voice="agent" runs={false} streaming={props.plan.streaming} item={props.plan.id} />
          </View>
          <If when={cut()}><View class="pointer-events-none absolute inset-x-0 bottom-0 h-24 bg-gradient-to-t from-card to-card/0" /></If>
        </View>
        <If when={props.plan.foldable}>
          <Button
            variant="outline"
            size="sm"
            class="self-center"
            label={open()() ? "Collapse plan" : "Expand plan"}
            expanded={open()()}
            onPress={() => {
              props.view.hold();
              open().set(!open()());
            }}
          />
        </If>
      </View>
      <If when={saving()}>{(folder) => <SaveDialog view={props.view} plan={props.plan} folder={folder()} onClose={() => saving.set(null)} />}</If>
    </View>
  );
}
