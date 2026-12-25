# vanish-assets

The files clients show and send. What may be read, and how it is served, is decided in
`vanish-workspace` (`assets`, `serve`, `attachments`, `favicon`). This crate is the layer that joins
it to the contract's methods, to HTTP and to the running server.

## What it covers

| Module | What it does |
| --- | --- |
| `lib` | answers the methods `assets.*` and `attachments.*` |
| `http`, `body` | answers the asset and upload addresses, streamed |
| `token` | signs the addresses of the images in a tool's output |
| `store` | the files of messages: takes uploads into a chat, stores pasted images, removes them |
| `images` | images inside a tool's output, and macOS icon files |

## What the caller supplies

- The signing key: 32 random bytes, kept in the secret store as `SIGNING_KEY`.
- `Host`: a thread's folder, a project's icon setting and clone state, a tool's output.
- The route: hand requests below `/api/assets/` and `/api/attachments/upload/` to `Assets::answer`.
- `claim` before a message with pending uploads is sent (the text of an Office document is written beside the
  copy, with `vanish-office`), `release` when it is then refused, and
  `remove_attachments` when a thread is deleted.

Bodies are streamed; only small previews, icons and tool images are read whole. Nothing runs while
idle: abandoned uploads are swept when an upload address is asked for.
