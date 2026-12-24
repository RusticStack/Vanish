// What `thread.copyReference` and others put on the clipboard.
import { Clipboard } from "nsh";
import { toast } from "../ui";

/** Copies a text and says so: `what` is "File path" or "Commit SHA". */
export async function copyReference(text: string, what: string) {
  if ((await Clipboard.writeText(text)) === "failed") toast({ type: "error", title: `Failed to copy ${what[0]!.toLowerCase()}${what.slice(1)}` });
  else toast({ type: "success", title: `${what} copied` });
}
