# vanish-assets

The files clients show and send. What may be read, and how it is served, is decided in
`vanish-workspace` (`assets`, `serve`, `attachments`, `favicon`). This crate is the layer that joins
it to the contract's methods, to HTTP and to the running server.

## What it covers

| Module | What it does |
| --- | --- |
| `lib` | answers the methods `assets.*` and `attachments.*` |
| `http`, `body` | answers the asset and upload addresses, streamed |
| `token` | signs the addresses of assets only this crate knows |
| `store` | the files of messages: takes uploads into a chat, stores pasted images, removes them |
| `revisions` | tells an unchanged HTML preview from an edited one |
| `images` | images inside a tool's output, and macOS icon files |
| `scripts` | the scripts put into pages an agent wrote |

## What the caller supplies

- The signing key: 32 random bytes, kept in the secret store as `SIGNING_KEY`.
- `Host`: a thread's folder, a project's icon setting and clone state, a tool's output.
- The route: hand requests below `/api/assets/` and `/api/attachments/upload/` to `Assets::answer`.
- `claim` before a message with pending uploads is sent (the text of an Office document is written beside the
  copy, with `vanish-office`), `release` when it is then refused, and
  `remove_attachments` when a thread is deleted.

Bodies are streamed. Read whole: previews and pages up to 5 MiB, icons, tool images. Nothing runs
while idle; abandoned uploads are swept when an upload address is asked for.

## Good to know

- Every connection is direct, so uploads have no smaller limit for relayed ones.
- A body that takes too long is answered with 408: 5 minutes in all, or for uploads over 50 MB a
  pause of 5 minutes.
- An image with EXIF data in a tool's output gets no size; the client measures it.
- An HTML page over the whole window also answers `Content-Length`.
- The page scripts keep their message names (`vanish/...`): clients listen for them.

## Missing

- Text extracted from documents. Text extracted earlier is copied and removed.
- `github-media`: GitHub gives these files only to a request with a token. The error returned is the
  one that makes a client load the address itself.
- `native-app-icon` and theme backgrounds: not found.
