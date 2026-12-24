// Opens the settings of one project or server. Not part of `api`, which features/settings itself uses.
import { setScope } from "../features/settings/scope";
import { navigate } from "./navigation";

export function openProjectSettings(server: string, project: string) {
  setScope({ server, project });
  navigate({ name: "settings", page: "projects" });
}

/** The accounts and agent programs of a server. */
export function openAccounts(server: string) {
  setScope({ server });
  navigate({ name: "settings", page: "providers" });
}
