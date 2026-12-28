// The text and the comment stay mounted while other chats use up the cache.
import { mount, signal, Storage, Text, View } from "nsh";
import { draftContexts, putContext, readContexts } from "../shell/contexts";
import { draft, flushDrafts, readDraft, setDraft, unsentChats } from "../shell/drafts";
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
      return { id: "sent", text: "Review", contexts: [context], models: [], restored: true, arrived: true, missingFiles: false };
    },
    finishRecovery: ({ projectId }, _id, unchanged) => unchanged && projectId !== "files",
  });
  await Promise.all(["same", "typing", "comment", "files", "space"].map((project) => readMessage(at(project))));
  await flushDrafts();
  status.set("Receipts checked");
}

mount(() => {
  useDiscarded();
  return (
  <View class="flex-1 bg-background">
    <Text class="text-foreground">{draft(key)}</Text>
    <Text class="text-foreground">{draftContexts(key).map((context) => context.label).join(" and ")}</Text>
    <Button label="Browse and edit" onPress={() => void edit()} />
    <Button label="Check receipts" onPress={() => void receipts()} />
    <Button label="Set aside files" onPress={() => void moveMessage(at("test"), at("test#moving"), "chat")} />
    <Text class="text-foreground">{unsentChats().map((item) => item.preview).join(" and ")}</Text>
    <Text class="text-foreground">{status()}</Text>
  </View>
  );
});
