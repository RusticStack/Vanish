// What adding a project asks for. Paths are read and joined on the server's side: Windows and
// Linux write them differently, and this app may run on the other one.
import type { AddedProject } from "./add-project";
import { fixtureAdding } from "./add-fixture";

export interface Folder {
  name: string;
  /** As the path field shows it once one is in it, with the separator at its end. */
  path: string;
}

export interface Listing {
  /** The folders in the typed path, or those that begin with its last part. */
  folders: Folder[];
  /** One level up; null at the top. */
  up: string | null;
  /** The typed folder does not exist: adding it makes it. */
  missing: boolean;
}

export interface Adding {
  /** The path to begin with: where the server keeps projects. */
  home(server: string): string;
  /** Each rejects with what the server said. */
  browse(server: string, path: string): Promise<Listing>;
  addFolder(server: string, path: string): Promise<AddedProject>;
  /** `repository` is an address or "owner/name" on GitHub. It ends when the clone is there. */
  clone(server: string, repository: string, into: string): Promise<AddedProject>;
  /** A new Git repository of this name in `into`. */
  create(server: string, name: string, into: string): Promise<AddedProject>;
}

// The invented folders stand in until the binding is there.
let data: Adding | null = null;
export const adding = () => (data ??= fixtureAdding());
