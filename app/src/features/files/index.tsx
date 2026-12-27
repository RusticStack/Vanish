// The files panel: the tree of the chat's folder, and a tab for each open file.
import { computed } from "nsh";
import { copyReference, keepSurface, registerCommands, type PanelProps } from "../../shell/api";
import { copyFileOf, folderNow, openFile, workspaceOf } from "./open";
import { FileSurface, type FileSurfaceControl } from "./surface";

export { AttachmentPanel } from "./attachment";
export { FileDialog } from "./dialog";
export { FilesOverlays } from "./overlays";

export function FilesPanel(props: PanelProps) {
  let surface: FileSurfaceControl | undefined;
  registerCommands([{ id: "preview.find", run: () => surface?.find() }]);
  const at = computed(() => workspaceOf(props.chat));
  registerCommands([
    {
      id: "thread.copyReference",
      get title() {
        return props.surface.kind === "file" ? "Copy file path" : "Copy folder path";
      },
      icon: "copy",
      run: () => {
        const { path: folder, windows } = folderNow(at());
        const text = props.surface.kind === "file" ? props.surface.resource : folder;
        if (text) void copyReference(windows ? text.replaceAll("/", "\\") : text, props.surface.kind === "file" ? "File path" : "Folder path");
      },
    },
    {
      id: "file.copy",
      title: "Copy file",
      icon: "copy",
      enabled: () => props.surface.kind === "file" && folderNow(at()).local,
      run: () => copyFileOf(props.chat, props.surface.resource!)?.(),
    },
  ]);
  return (
    <FileSurface
      at={at()}
      path={props.surface.kind === "file" ? (props.surface.resource ?? null) : null}
      place={props.surface.place}
      onOpen={(path, { focus: _, ...how }) => void openFile(props.chat, path, { ...how, in: "panel", exact: how.line === undefined })}
      onFolder={(path) => void openFile(props.chat, path || ".", { in: "panel" })}
      onEdit={() => keepSurface(props.surface.id)}
      control={(control) => (surface = control)}
    />
  );
}
