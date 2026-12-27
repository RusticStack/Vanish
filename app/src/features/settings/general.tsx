// Notifications, the sidebar, confirmations and how things are shown.
import { setting } from "../../shell/api";
import { CataloguePage } from "./page";

export function GeneralPage() {
  // Threads that work stay in their workspace.
  return <CataloguePage page="general" hidden={(entry) => entry.id === "working-shelf" && setting("sidebarProjectFolders")} />;
}
