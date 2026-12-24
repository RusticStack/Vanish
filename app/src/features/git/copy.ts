import { Clipboard } from "nsh";
import { toast } from "../../ui";

/** Copies a text; `what` names it when that fails. */
export async function copy(text: string, what: string) {
  const written = await Clipboard.writeText(text).catch(() => "failed" as const);
  if (written === "failed") toast({ type: "error", title: `Failed to copy ${what}` });
}
