// The text and the comment stay mounted while other chats use up the cache.
import { mount, signal, Storage, Text, View } from "nsh";
import { draftContexts, putContext, readContexts } from "../shell/contexts";
import { draft, flushDrafts, readDraft, setDraft } from "../shell/drafts";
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

mount(() => (
  <View class="flex-1 bg-background">
    <Text class="text-foreground">{draft(key)}</Text>
    <Text class="text-foreground">{draftContexts(key).map((context) => context.label).join(" and ")}</Text>
    <Button label="Browse and edit" onPress={() => void edit()} />
    <Text class="text-foreground">{status()}</Text>
  </View>
));
