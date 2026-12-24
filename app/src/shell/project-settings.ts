// Opens the settings of one project. Not part of `api`, which features/settings itself uses.
import { setScope } from "../features/settings/scope";
import { navigate } from "./navigation";

export function openProjectSettings(server: string, project: string) {
  setScope({ server, project });
  navigate({ name: "settings", page: "projects" });
}
