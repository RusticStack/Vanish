// The drive holding the local copies has run out of space.
import { host, Storage } from "nsh";

const save = Storage.setItem;
let full = true;
host.on("space", () => { full = false; });
Object.assign(Storage, {
  async setItem(key: string, value: string) {
    if (full && (key.startsWith("vanish.draft.") || key.startsWith("vanish.file-draft.") || key === "vanish.workflow-drafts")) {
      throw new Error("No space left for a draft.");
    }
    return save(key, value);
  },
});
await import("../../App");
