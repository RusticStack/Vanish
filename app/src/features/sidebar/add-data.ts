// What adding a project asks for. Paths are read and joined in Rust, the way the server's system
// writes them: this app may run on another one.
import { FileDialog } from "nsh/desktop";
import { Live, NewProjects } from "vanish-native";
import { fixtureAdding, fixtureFolder } from "./add-fixture";

export type { NewProjectFolder, NewProjectListing } from "vanish-native";

export type Adding = Pick<typeof NewProjects, "home" | "newProjectsFolder" | "browse" | "addFolder" | "cloneRepository" | "create" | "here" | "folders">;

let data: Adding | null = null;
export const adding = () => (data ??= Live.fixtures() ? fixtureAdding() : NewProjects);

/** The folder of this computer chosen in the dialog of the system, which no test can answer; null when it is closed without one. */
export const chooseFolder = (): Promise<string | null> => (Live.fixtures() ? fixtureFolder() : FileDialog.openFolder());
