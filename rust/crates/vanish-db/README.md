# vanish-db

The store every other part of the server keeps its data in.

- `Database::open(path)` opens one SQLite file with the settings of the TypeScript server: WAL,
  `synchronous=NORMAL`, foreign keys, 5 s busy timeout, 128 MiB journal limit, incremental
  auto-vacuum on new files, temporary tables in memory. A damaged file fails with the message that
  says how to recover.
- `update(&[Schema { owner, steps }, ..])`: brings the file to the version of the program. The server
  calls it once with the schemas of all crates; `migrate(schema)` does the same for one of them and
  is for tests and other users of a single crate. Each step runs once, in order, in a transaction of
  its own. `user_version` is the number of all applied steps.
- Before a file that has data gets a step, it is copied to `<file>.v<version>`; only the last copy
  stays. A file with more steps than the program knows is refused.
- The text of each applied step is remembered as a hash (line ends and indentation do not count). A
  file made with another text is refused: a development build says "delete this folder".

**Changing tables.** Until the first version the owner uses, change step 1 of the crate and delete
your data folders. From then on, only append steps, and pin the hash of the shipped ones in a test.
- `write(|tx| ..)`: one writing connection, one transaction per call, rollback on error or panic.
  Calls run in order and finish even if the caller is cancelled.
- `read(|connection| ..)`: up to four read-only connections, each call on one snapshot.
- Prepared statements: use `prepare_cached`; each connection keeps 64.
- `close()`: waits for running work, checkpoints the log into the file and closes, so the single
  file is a complete copy.
- `OwnerLock`: one server per data folder. Windows holds `server-owner.lock` open without delete
  sharing; Unix locks the folder. No polling, and the system releases it when the process dies.

`vanish_db::rusqlite` is re-exported so that every crate uses the same SQLite.

No thread or connection is kept busy while idle: work runs on tokio's blocking pool.

Replaces `persistence/Sqlite.ts` (settings only) and `serverOwnership.ts`. Migrations are not
ported: there is no existing data. The checks for an older background-service owner are not ported.

Tested on Windows only.
