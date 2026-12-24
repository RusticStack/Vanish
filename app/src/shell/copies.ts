// Copies of what the app shows: put where the user says, or handed to another app of a phone.
import { FileDialog } from "nsh/desktop";
import { OtherApps } from "vanish-native";
import { onPhone } from "../ui/form";

type Write = (path: string) => Promise<unknown>;

/** Asks where a copy goes; `write` puts it there. */
export async function saveAs(name: string, write: Write) {
  if (onPhone()) {
    const path = OtherApps.place(name);
    await write(path);
    await OtherApps.save(path);
    return;
  }
  const path = await FileDialog.saveFile({ fileName: name });
  if (path) await write(path);
}

/** The phone's share sheet with a copy. */
export async function shareAs(name: string, write: Write) {
  const path = OtherApps.place(name);
  await write(path);
  await OtherApps.share(path);
}
