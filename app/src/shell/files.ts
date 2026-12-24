// How the chat, the terminal and others open files and diffs. Not part of `api`: the two
// features themselves use `api`, and they would import each other.
export { openDiff, type DiffScope, type OpenDiffOptions } from "../features/diff/open";
export { fileMenu, fullPath, openFile, type FilePlace, type OpenFileOptions } from "../features/files/open";
export { editorsOf, openInEditor, preferredEditor } from "../features/files/open";
export { chooseEditor } from "../features/files/state";
