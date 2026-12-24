// What adding a project asks for. Paths are read and joined in Rust, the way the server's system
// writes them: this app may run on another one.
import { Live, NewProjects } from "vanish-native";
import { fixtureAdding } from "./add-fixture";

export type { NewProjectFolder, NewProjectListing } from "vanish-native";

export type Adding = Pick<typeof NewProjects, "home" | "newProjectsFolder" | "browse" | "addFolder" | "cloneRepository" | "create" | "here" | "folders">;

let data: Adding | null = null;
export const adding = () => (data ??= Live.fixtures() ? fixtureAdding() : NewProjects);
