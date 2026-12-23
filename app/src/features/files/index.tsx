// A placeholder for the files task, which keeps the exports.
import { Placeholder, type PanelProps } from "../../shell/api";

export { fileMenu, openDiff, openFile, type DiffScope, type FilePlace, type OpenDiffOptions, type OpenFileOptions } from "./open";

export function FilesPanel(_props: PanelProps) {
  return <Placeholder name="Files" icon="files" />;
}
