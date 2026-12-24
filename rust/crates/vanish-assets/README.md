# vanish-assets

The files clients show and send. What may be read, and how it is served, is decided in
`vanish-workspace` (`assets`, `serve`, `attachments`, `favicon`). This crate is the layer that joins
it to the contract's methods, to HTTP and to the running server.

## What it covers

| Module | Replaces (apps/server/src unless noted) |
| --- | --- |
| `lib` | the handlers of `assets.*` and `attachments.*` in `ws.ts` |
| `http`, `body` | the asset and upload routes of `http.ts` |
| `store` | `persistChatAttachments` in `ws.ts`, `orchestration-v2/AttachmentClaims.ts`, `cleanupAttachments` of `ResourceCleanupService.ts` |
| `revisions` | `assets/WorkspacePreviewRevisions.ts` |
| `images` | `assets/icns.ts`, `toolOutputImages` in `packages/shared/src/toolOutput.ts` |
| `scripts` | the page scripts of `packages/shared/src/{htmlRender,mcpApp}.ts` |

## What the caller supplies

- The signing key: 32 random bytes, kept in the secret store as `SIGNING_KEY`.
- `Host`: a thread's folder, a project's icon setting and clone state, a tool's output.
- The route: hand requests below `/api/assets/` and `/api/attachments/upload/` to `Assets::answer`.
- `claim` before a message with pending uploads is sent (the text of an Office document is written beside the
  copy, with `vanish-office`), `release` when it is then refused, and
  `remove_attachments` when a thread is deleted.

Bodies are streamed. Read whole: previews and pages up to 5 MiB, icons, tool images. Nothing runs
while idle; abandoned uploads are swept when an upload address is asked for.

## Differences from the original

- Every connection is direct, so there is no 50 MB limit for relayed ones.
- A body that takes too long is answered with 408: 5 minutes in all, or for uploads over 50 MB a
  pause of 5 minutes.
- An image with EXIF data in a tool's output gets no size; the client measures it.
- An HTML page over the whole window also answers `Content-Length`.
- The page scripts keep today's message names (`vanish/...`): clients listen for them.

## Missing

- Text extracted from documents (`DocumentText.ts`). Text extracted earlier is copied and removed.
- Pixel sizes of images in replies and of viewed images (`MessageMediaSizes.ts`).
- `github-media`: GitHub gives these files only to a request with a token. The error returned is the
  one that makes a client load the address itself.
- `native-app-icon` (macOS only) and theme backgrounds (dropped): not found.
- `PendingUploadOwners.ts`: only the MCP tools use it.
