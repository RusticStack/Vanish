// How the chat, the terminal and others open files and diffs. Not part of `api`: the two
// features themselves use `api`, and they would import each other.
export { openDiff, openNewDiff, type DiffScope, type OpenDiffOptions } from "../features/diff/open";
export { chooseEditor, editorEntries, editorsOf, openFavorite, openInEditor, preferredEditor } from "../features/files/open";
export { fileMenu, folderNow, fullPath, openAttachment, openFile, relativePath, revealIn, revealLabelOf, saveCopyOf, workspaceOf, type FilePlace, type OpenFileOptions } from "../features/files/open";
