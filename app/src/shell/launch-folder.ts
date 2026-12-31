// `vanish <folder>`: the command line starts the app's program with a folder as its argument.
import { stat } from "fs/promises";
import { effect, untracked } from "nsh";
import { Application } from "nsh/desktop";
import { NewProjects } from "vanish-native";
import { toast } from "../ui";
import { client, localKey } from "./client";
import { navigate } from "./navigation";
import { focusMain } from "./notify";

const rooted = /^(?:[\\/]|[A-Za-z]:)/;

/** The folder a start asks for. Options and links are none. */
function folderIn({ args, cwd }: { args: readonly string[]; cwd: string }): string | null {
  const given = args.find((arg) => arg !== "" && !arg.startsWith("-") && !/^[a-z][a-z0-9+.-]+:/i.test(arg));
  if (!given) return null;
  return rooted.test(given) || !cwd ? given : `${cwd}/${given}`;
}

async function open(folder: string) {
  const isFolder = await stat(folder).then((found) => found.isDirectory()).catch(() => false);
  // The command line has checked it, so this is an argument of something else.
  if (!isFolder) return console.warn("started with an argument that is no folder");
  try {
    // One that is a project already is only opened.
    const server = localKey();
    navigate({ name: "draft", server, projectId: await NewProjects.addFolder(server, folder) });
  } catch (error) {
    toast({ type: "error", title: "Could not open the folder", description: error instanceof Error ? error.message : String(error) });
  }
}

/** Call once in the main window. */
export function useLaunchFolder() {
  let waiting = folderIn(Application.launch());
  effect(() => {
    if (!client().connections().some((one) => one.server === localKey() && one.connected)) return;
    const folder = waiting;
    waiting = null;
    if (folder) untracked(() => void open(folder));
  });
  Application.on("secondInstance", (start) => {
    focusMain();
    const folder = folderIn(start);
    if (folder) void open(folder);
  });
}
