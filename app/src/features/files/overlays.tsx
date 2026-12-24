// What the files feature shows over the app, and its commands that work everywhere.
import { batch, signal, untracked } from "nsh";
import { currentChat, registerCommands } from "../../shell/api";
import { TurnOpening } from "../diff/opening";
import { FileDialog } from "./dialog";
import { dialogFile, openFavorite } from "./open";
import { FilePicker } from "./picker";
import { ContentSearch } from "./search";

export function FilesOverlays() {
  const shown = signal<"picker" | "search" | null>(null);
  const toggle = (what: "picker" | "search") =>
    batch(() => {
      dialogFile.set(null);
      shown.set(untracked(shown) === what ? null : what);
    });
  registerCommands([
    { id: "filePicker.toggle", title: "Go to file", icon: "file-search", keywords: ["open file"], run: () => toggle("picker") },
    { id: "projectSearch.toggle", title: "Search project contents", icon: "text-search", keywords: ["find in files"], run: () => toggle("search") },
    {
      id: "editor.openFavorite",
      title: "Open in editor",
      icon: "square-arrow-out-up-right",
      run: () => void openFavorite(untracked(currentChat), untracked(dialogFile)?.path),
    },
  ]);
  return (
    <>
      <FilePicker open={shown() === "picker"} onClose={() => shown.set(null)} />
      <ContentSearch open={shown() === "search"} onClose={() => shown.set(null)} />
      <FileDialog />
      <TurnOpening />
    </>
  );
}
