# vanish-workspace

Projects on disk for the Vanish server. Calls block; run them off the async runtime.

## What it covers

| Module | Replaces (apps/server/src unless noted) |
| --- | --- |
| `paths`, `root`, `known` | `workspace/WorkspacePaths.ts`, `KnownWorkspaces.ts`, `hostDrivePath.ts` |
| `files`, `media` | `workspace/WorkspaceFileSystem.ts`, `fileHeaderMimeType.ts` |
| `entries`, `index`, `rank`, `content` | `workspace/WorkspaceEntries.ts`, `WorkspaceSearchIndex.ts`, `IgnorePatterns.ts` |
| `folders` | `workspace/WorkspaceFolders.ts` (scan, discovery, states, submodules) |
| `project`, `favicon` | `project/T3ProjectFileLoader.ts`, `ProjectFaviconResolver.ts` |
| `attachments` | `attachmentStore.ts`, `attachmentPaths.ts`, `imageMime.ts`, `assets/AttachmentUpload.ts` |
| `assets`, `serve`, `signer`, `dimensions` | `assets/AssetAccess.ts`, `MediaFile.ts`, `PayloadSigner.ts`, the asset part of `http.ts` |

The caller supplies Git (`git::Git`), the server's records of known folders
(`known::KnownRoots`), the 32-byte signing key and the HTTP routes. Before issuing a
`WorkspaceFile` or `DraftWorkspaceFile` URL it checks the folder with
`known::assert_contains`. Wire shapes are local until `vanish-contracts` replaces them.

## Missing

- Task folders, `restoreMissingWorktree`, the workspace lease, layout command approvals.
- Scratch and named project folders (`ManagedProjectFolders.ts`), cloning, project
  records, agent session import, repository identity.
- Running setup scripts in a terminal; only `t3.json` and their environment are here.
- MCP app and HTML-render script injection (`serve::respond` takes only the preview
  script; an `McpApp` asset needs its bootstrap added by the MCP app owner), document
  text extraction, source control media, tool output images, native app icons, theme
  backgrounds, the weak-ETag `If-Modified-Since` of static files.
- Image proof by content for misnamed images, and `.icns` favicons (macOS).

## Differences from the original

- Fuzzy ranking has no frecency or git-modified boost; `status:` filters match nothing
  but unmodified files.
- Content search orders files newest first and stops after 5 s, not 250 ms per page.
- The index is rebuilt after a change instead of patched; it is capped at 500,000 files.
- Reads have no lane and timeout guard against a hung disk.
- Windows: reserved device names, streams and names ending in dots or spaces are refused;
  `\??\` paths count as network paths; media revisions use the write time (no change time).
- Discovery does not open network folders a `.code-workspace` lists (it dropped them anyway).

## Tests

`cargo test -p vanish-workspace` needs `git`. File-link cases print `SKIPPED` on a
Windows user that cannot create symbolic links; folder links are tested with junctions.
