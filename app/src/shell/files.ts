// How the chat, the terminal and others open files and diffs. Not part of `api`: the files
// feature itself uses `api`, and the two would import each other.
export { fileMenu, openDiff, openFile, type DiffScope, type FilePlace, type OpenDiffOptions, type OpenFileOptions } from "../features/files";
