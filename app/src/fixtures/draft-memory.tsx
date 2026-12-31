// The text and the comment stay mounted while other chats use up the cache.
import { mount, signal, Storage, Text, View } from "nsh";
import { NewChats } from "vanish-native";
import { copyContexts, draftContexts, putContext, readContexts } from "../shell/contexts";
import { draft, flushDrafts, readDraft, setDraft, unsentChats } from "../shell/drafts";
import { moveNotes, takeMoveNotes } from "../shell/move-notes";
import { moveMessage, provideDraftFiles, readMessage, useDiscarded } from "../shell/unsent";
import { Button } from "../ui";

const key = "test/open";
const hidden = "test/other";
const status = signal("");
const visit = () => Promise.all(Array.from({ length: 96 }, (_, n) =>
  Promise.all([readDraft(`other/${n}`), readContexts(`other/${n}`)])));

async function edit() {
  setDraft(hidden, "in progress");
  await visit();
  setDraft(key, "new value");
  putContext(key, { kind: "mention", id: "file", label: "folder", path: "folder" });
  await flushDrafts();
  await visit();
  const saved = await Storage.getItem(`vanish.draft.${hidden}`);
  const [text, contexts] = await Promise.all([readDraft(hidden), readContexts(key)]);
  status.set(`${saved} / ${text} / ${contexts.length} saved`);
}

provideDraftFiles({
  count: async (at) => at.projectId === "test#arrived" ? 2 : 0,
  move: async () => {
    const list = JSON.parse((await Storage.getItem("vanish.unsent-chats")) ?? "[]") as { key: string; incoming?: boolean }[];
    if (list.some((item) => item.key === "new/local/test#moving" && item.incoming)) status.set("Destination recorded before ownership changed");
    return 3;
  },
  drop: () => {},
});

const at = (projectId: string) => ({ server: "local", projectId, chat: null });

async function failedSwap() {
  const key = "new/local/swap";
  await readMessage(at("swap"));
  setDraft(key, "Keep this draft");
  putContext(key, { kind: "mention", id: "doc", label: "doc", path: "doc" });
  let owner = "swap";
  provideDraftFiles({
    count: async (at) => at.projectId === owner ? 1 : 0,
    move: (from, to) => {
      if (from.projectId !== owner) throw new Error("Wrong owner");
      owner = to.projectId!;
      return 1;
    },
    drop: () => {},
  });
  const { handOver } = NewChats;
  Object.assign(NewChats, { handOver: async () => { throw new Error("Could not save the ids"); } });
  try {
    await moveMessage(at("swap"), at("swap#other"), "chat", true);
  } catch (error) {
    if (error instanceof Error && error.message === "Could not save the ids") status.set(`Attachment belongs to ${owner}`);
  } finally {
    Object.assign(NewChats, { handOver });
  }
}

async function retryRestore() {
  const source = "stash/review";
  await Promise.all([readContexts(source), readContexts(key)]);
  copyContexts(source, key);
  await flushDrafts();
  // The app stopped before retiring the stash. The user edited the copy before retrying.
  putContext(key, { kind: "mention", id: "doc", path: "notes", label: "Edited" });
  const retire = copyContexts(source, key);
  if (await flushDrafts()) retire();
  await flushDrafts();
  status.set("Restored");
}

async function receipts() {
  const context = { kind: "mention", id: "a", label: "a", path: "a" } as const;
  provideDraftFiles({
    move: () => 0,
    drop: () => {},
    recover: async ({ projectId }) => {
      const key = `new/local/${projectId}`;
      await Promise.all([readDraft(key), readContexts(key)]);
      // The final values alone cannot tell these edits from the copy on disk.
      if (projectId === "typing") {
        setDraft(key, "Review this too");
        setDraft(key, "Review");
      }
      if (projectId === "comment") {
        putContext(key, { ...context, label: "changed" });
        putContext(key, context);
      }
      return { id: "sent", text: "Review", contexts: [context], models: [], restored: true, arrived: true, missingFiles: false, deferred: false, freshContext: false };
    },
    finishRecovery: ({ projectId }, _id, unchanged) => unchanged && projectId !== "files",
  });
  await Promise.all(["same", "typing", "comment", "files", "space"].map((project) => readMessage(at(project))));
  await flushDrafts();
  status.set("Receipts checked");
}

mount(() => {
  useDiscarded();
  const from = { server: "desk", thread: "source" };
  const versions = moveNotes(from, undefined, () => "");
  const move = async () => {
    await versions.keep(versions.note());
    await versions.keep(versions.note());
    versions.edit("Newer instruction");
    const restoring = versions.restore();
    versions.edit("Changed during save");
    versions.edit("Newer instruction");
    await restoring;
    const current = versions.note();
    await takeMoveNotes(from, { server: "laptop", thread: "received" });
    await flushDrafts();
    status.set("Moved · " + current);
  };
  return (
  <View class="flex-1 bg-background">
    <Text class="text-foreground">{draft(key)}</Text>
    <Text class="text-foreground">{draftContexts(key).map((context) => context.label).join(" and ")}</Text>
    <Button label="Browse and edit" onPress={() => void edit()} />
    <Button label="Check receipts" onPress={() => void receipts()} />
    <Button label="Retry restore" onPress={() => void retryRestore()} />
    <Button label="Fail a swap" onPress={() => void failedSwap()} />
    <Button label="Set aside files" onPress={() => void moveMessage(at("test"), at("test#moving"), "chat")} />
    <Text class="text-foreground">{unsentChats().map((item) => item.preview).join(" and ")}</Text>
    <If when={versions.loaded()}>
      <Button label="Move saved notes" onPress={() => void move()} />
    </If>
    <Text class="text-foreground">{status()}</Text>
  </View>
  );
});
