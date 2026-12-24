//! The tables (DESIGN.md section 2). Every record keeps its contract JSON in `body`; a column
//! exists only where SQL filters, joins or sorts on it. Times are integer milliseconds.

use vanish_db::Schema;

pub const SCHEMA: Schema = Schema {
    owner: "core",
    steps: &[TABLES],
};

const TABLES: &str = "
CREATE TABLE events (
  seq INTEGER PRIMARY KEY AUTOINCREMENT,
  thread_id TEXT,
  project_id TEXT,
  type TEXT NOT NULL,
  command_id TEXT,
  at INTEGER NOT NULL,
  body TEXT NOT NULL
);
CREATE INDEX events_thread ON events (thread_id, seq) WHERE thread_id IS NOT NULL;
CREATE INDEX events_project ON events (project_id, seq) WHERE project_id IS NOT NULL;
CREATE INDEX events_command ON events (command_id) WHERE command_id IS NOT NULL;

CREATE TABLE receipts (
  command_id TEXT PRIMARY KEY,
  thread_id TEXT,
  project_id TEXT,
  type TEXT NOT NULL,
  accepted_at INTEGER NOT NULL,
  result_seq INTEGER NOT NULL,
  status TEXT NOT NULL,
  error TEXT
) WITHOUT ROWID;

CREATE TABLE outbox (
  id TEXT NOT NULL UNIQUE,
  thread_id TEXT NOT NULL,
  command_id TEXT NOT NULL,
  type TEXT NOT NULL,
  lane TEXT NOT NULL,
  status TEXT NOT NULL,
  attempts INTEGER NOT NULL,
  available_at INTEGER NOT NULL,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL,
  completed_at INTEGER,
  last_error TEXT,
  body TEXT NOT NULL
);
CREATE INDEX outbox_pending ON outbox (lane, available_at) WHERE status = 'pending';
CREATE INDEX outbox_open ON outbox (thread_id) WHERE status IN ('pending', 'running');
CREATE INDEX outbox_failed ON outbox (thread_id) WHERE status = 'failed';
CREATE INDEX outbox_settled ON outbox (completed_at) WHERE status IN ('succeeded', 'cancelled');
CREATE INDEX outbox_command ON outbox (command_id);
CREATE INDEX outbox_steers ON outbox (thread_id) WHERE type = 'provider-turn.steer';

CREATE TABLE projects (
  id TEXT PRIMARY KEY,
  workspace_root TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  deleted_at INTEGER,
  body TEXT NOT NULL
) WITHOUT ROWID;
CREATE INDEX projects_root ON projects (workspace_root);

CREATE TABLE threads (
  id TEXT NOT NULL UNIQUE,
  project_id TEXT NOT NULL,
  parent_id TEXT,
  root_id TEXT NOT NULL,
  archived_at INTEGER,
  deleted_at INTEGER,
  settled_at INTEGER,
  worktree TEXT,
  updated_at INTEGER NOT NULL,
  origin TEXT,
  origin_fork INTEGER NOT NULL DEFAULT 0,
  -- The thread as the last import gave it, to tell what the user has changed since.
  origin_import TEXT,
  -- An imported thread that has taken a turn here; a later import leaves it alone.
  ran_here INTEGER NOT NULL DEFAULT 0,
  -- For a fork of a run: the source's run ids it shows, fixed when it was made.
  fork_runs TEXT,
  body TEXT NOT NULL
);
CREATE INDEX threads_project ON threads (project_id);
CREATE INDEX threads_live ON threads (updated_at, id)
  WHERE deleted_at IS NULL AND archived_at IS NULL;
CREATE INDEX threads_settled ON threads (settled_at) WHERE settled_at IS NOT NULL;
CREATE INDEX threads_parent ON threads (parent_id) WHERE parent_id IS NOT NULL;
-- Who else works in the worktree of a chat that settled.
CREATE INDEX threads_worktree ON threads (worktree)
  WHERE worktree IS NOT NULL AND deleted_at IS NULL;
CREATE INDEX threads_origin ON threads (origin) WHERE origin IS NOT NULL;
-- The threads that go to another server, or will when their turn ends.
CREATE INDEX threads_moving ON threads (id)
  WHERE json_extract(body, '$.handoff.state') IN ('pending', 'departing');
-- Usage-limit recovery looks for the threads with one armed.
CREATE INDEX threads_limit_recovery ON threads (id)
  WHERE json_extract(body, '$.limitRecovery') IS NOT NULL;
-- The threads somebody still works in: looked through for branches and for what may settle.
CREATE INDEX threads_unsettled ON threads (updated_at)
  WHERE deleted_at IS NULL AND archived_at IS NULL AND settled_at IS NULL;
-- The threads with a pull request, those still read (neither archived nor settled) first.
CREATE INDEX threads_pull_requests ON threads (archived_at, settled_at)
  WHERE deleted_at IS NULL
    AND (json_extract(body, '$.pullRequests[0]') IS NOT NULL
      OR json_extract(body, '$.linkedPullRequest') IS NOT NULL
      OR json_extract(body, '$.branchPullRequest') IS NOT NULL);

-- Settlements whose settle script has not started. Written with the settlement, so that a stop in
-- between loses none; a thread that moves to another worktree loses its row in the same write.
CREATE TABLE settle_scripts (
  thread_id TEXT PRIMARY KEY,
  settled_at INTEGER NOT NULL
) WITHOUT ROWID;

-- The thread's shell row, derived after every write that can change it.
CREATE TABLE shell (
  thread_id TEXT PRIMARY KEY,
  body TEXT NOT NULL,
  -- For a fork that shows the source's items: a change there changes this row.
  source TEXT,
  items INTEGER NOT NULL,
  -- Whether the thread's messages are in the search index.
  searched INTEGER NOT NULL
);
CREATE INDEX shell_source ON shell (source) WHERE source IS NOT NULL;

-- The shell row as a compact snapshot sends it, with a slot for each string it may intern, and
-- those strings as JSON. Apart from `shell` so that several rows share a page: a list of
-- thousands is put together from a few hundred pages.
CREATE TABLE shell_wire (
  thread_id TEXT PRIMARY KEY,
  wire TEXT NOT NULL,
  slots TEXT NOT NULL
);

CREATE TABLE runs (
  id TEXT NOT NULL UNIQUE,
  thread_id TEXT NOT NULL,
  ordinal INTEGER NOT NULL,
  status TEXT NOT NULL,
  completed_at INTEGER,
  -- A delegated completion is still to be delivered.
  owes INTEGER NOT NULL DEFAULT 0,
  body TEXT NOT NULL
);
CREATE INDEX runs_owing ON runs (thread_id) WHERE owes = 1;
-- A restart continuation whose start failed, and may still need its retry.
CREATE INDEX runs_failed_continuation ON runs (thread_id)
  WHERE status = 'failed' AND json_extract(body, '$.restartContinuationOfRunId') IS NOT NULL;
CREATE INDEX runs_thread ON runs (thread_id, ordinal);
CREATE INDEX runs_ended ON runs (thread_id, completed_at, ordinal);
CREATE INDEX runs_hidden ON runs (thread_id, status)
  WHERE status IN ('queued', 'cancelled', 'rolled_back');
CREATE INDEX runs_live ON runs (thread_id, ordinal)
  WHERE status IN ('queued', 'preparing', 'starting', 'running', 'waiting');

CREATE TABLE items (
  row INTEGER PRIMARY KEY,
  id TEXT NOT NULL UNIQUE,
  thread_id TEXT NOT NULL,
  ordinal INTEGER NOT NULL,
  run_id TEXT,
  node_id TEXT,
  type TEXT NOT NULL,
  status TEXT NOT NULL,
  inline_output INTEGER NOT NULL DEFAULT 0,
  body TEXT NOT NULL
);
CREATE INDEX items_thread ON items (thread_id, ordinal);
CREATE INDEX items_run ON items (run_id, ordinal) WHERE run_id IS NOT NULL;
CREATE INDEX items_run_type ON items (run_id, type, ordinal) WHERE run_id IS NOT NULL;
CREATE INDEX items_thread_run ON items (thread_id, run_id);
CREATE INDEX items_open ON items (thread_id, ordinal)
  WHERE status IN ('pending', 'running', 'waiting');
CREATE INDEX items_user ON items (thread_id, ordinal) WHERE type = 'user_message';
-- A steer no agent confirmed reading, whose sender is still to be told.
CREATE INDEX items_dropped ON items (thread_id, run_id)
  WHERE type = 'user_message' AND status = 'cancelled';
CREATE INDEX items_node ON items (node_id) WHERE node_id IS NOT NULL;
CREATE INDEX items_message ON items (thread_id, json_extract(body, '$.messageId'), ordinal)
  WHERE type IN ('user_message', 'assistant_message');
CREATE INDEX items_failed ON items (thread_id) WHERE type = 'error' AND status = 'failed';

-- Positions taken for items that are not written yet. An item that is stored keeps its
-- position in `items`, and its row here is removed.
CREATE TABLE positions (
  thread_id TEXT NOT NULL,
  item_id TEXT NOT NULL,
  ordinal INTEGER NOT NULL,
  PRIMARY KEY (thread_id, item_id)
) WITHOUT ROWID;
CREATE INDEX positions_ordinal ON positions (thread_id, ordinal);

CREATE TABLE messages (
  row INTEGER PRIMARY KEY,
  id TEXT NOT NULL UNIQUE,
  thread_id TEXT NOT NULL,
  run_id TEXT,
  created_at INTEGER NOT NULL,
  body TEXT NOT NULL
);
CREATE INDEX messages_thread ON messages (thread_id, created_at, id);
CREATE INDEX messages_run ON messages (run_id) WHERE run_id IS NOT NULL;
-- The wakes already sent for a run's delegated tasks.
CREATE INDEX messages_completion ON messages
  (thread_id, json_extract(body, '$.delegatedCompletion.parentRunId'))
  WHERE json_extract(body, '$.delegatedCompletion.parentRunId') IS NOT NULL;
CREATE INDEX messages_user ON messages (thread_id, json_extract(body, '$.updatedAt'), id)
  WHERE json_extract(body, '$.role') = 'user';

-- Attempts, nodes, provider threads and turns, requests, plans, checkpoint scopes,
-- checkpoints and handoffs.
CREATE TABLE records (
  thread_id TEXT NOT NULL,
  kind TEXT NOT NULL,
  id TEXT NOT NULL,
  run_id TEXT,
  status TEXT,
  owner_id TEXT,
  native_id TEXT,
  -- A provider thread with background tasks still running.
  pending INTEGER NOT NULL DEFAULT 0,
  -- For a provider thread, the thread its owner node belongs to.
  owner_thread TEXT,
  body TEXT NOT NULL,
  UNIQUE (id, kind)
);
CREATE INDEX records_pending ON records (thread_id) WHERE pending = 1;
CREATE INDEX records_owned ON records (owner_thread) WHERE owner_thread IS NOT NULL;
CREATE INDEX records_owned_open ON records (owner_thread)
  WHERE owner_thread IS NOT NULL AND (status = 'active' OR pending = 1);
CREATE INDEX records_asking ON records (thread_id) WHERE kind = 'request' AND status = 'pending';
CREATE INDEX records_thread ON records (thread_id, kind);
CREATE INDEX records_open ON records (thread_id, kind)
  WHERE status IN ('pending', 'starting', 'running', 'waiting', 'active');
CREATE INDEX records_run ON records (run_id, kind) WHERE run_id IS NOT NULL;
CREATE INDEX records_owner ON records (owner_id) WHERE owner_id IS NOT NULL;
CREATE INDEX records_native ON records (native_id) WHERE native_id IS NOT NULL;
CREATE INDEX records_node ON records (json_extract(body, '$.nodeId'), kind)
  WHERE kind IN ('provider_turn', 'checkpoint');
CREATE INDEX records_turn_requests ON records (json_extract(body, '$.providerTurnId'))
  WHERE kind = 'request';
CREATE INDEX records_runless ON records (thread_id, json_extract(body, '$.startedAt'), id)
  WHERE kind = 'node' AND run_id IS NULL;
CREATE INDEX records_ready ON records (thread_id, json_extract(body, '$.appRunOrdinal'))
  WHERE kind = 'checkpoint' AND status = 'ready';
CREATE INDEX records_baseline ON records (thread_id) WHERE kind = 'checkpoint' AND run_id IS NULL;
CREATE INDEX records_capturing ON records (thread_id)
  WHERE kind = 'checkpoint' AND status IN ('pending', 'capturing');

CREATE TABLE subagents (
  id TEXT NOT NULL UNIQUE,
  thread_id TEXT NOT NULL,
  child_thread_id TEXT,
  run_id TEXT,
  status TEXT NOT NULL,
  delivery TEXT,
  provider_thread_id TEXT,
  remote INTEGER NOT NULL DEFAULT 0,
  -- A delegated task in another thread that has no result yet.
  owes INTEGER NOT NULL DEFAULT 0,
  body TEXT NOT NULL
);
CREATE INDEX subagents_open ON subagents (thread_id)
  WHERE status IN ('pending', 'running', 'waiting');
CREATE INDEX subagents_owing ON subagents (child_thread_id) WHERE owes = 1;
CREATE INDEX subagents_thread ON subagents (thread_id);
CREATE INDEX subagents_child ON subagents (child_thread_id) WHERE child_thread_id IS NOT NULL;
CREATE INDEX subagents_provider_thread ON subagents (provider_thread_id)
  WHERE provider_thread_id IS NOT NULL;
CREATE INDEX subagents_remote ON subagents (remote) WHERE remote = 1;

CREATE TABLE transfers (
  id TEXT NOT NULL UNIQUE,
  source_thread_id TEXT NOT NULL,
  target_thread_id TEXT NOT NULL,
  target_run_id TEXT,
  type TEXT NOT NULL,
  status TEXT NOT NULL,
  body TEXT NOT NULL
);
CREATE INDEX transfers_source ON transfers (source_thread_id, status);
CREATE INDEX transfers_target ON transfers (target_thread_id, status);

CREATE TABLE provider_sessions (
  id TEXT NOT NULL UNIQUE,
  -- The thread it was last written for. A detach removes the binding and leaves this.
  thread_id TEXT,
  status TEXT NOT NULL,
  updated_at INTEGER NOT NULL,
  body TEXT NOT NULL
);
CREATE INDEX provider_sessions_live ON provider_sessions (thread_id)
  WHERE status NOT IN ('stopped', 'error');
CREATE TABLE session_threads (
  session_id TEXT NOT NULL,
  thread_id TEXT NOT NULL,
  PRIMARY KEY (session_id, thread_id)
) WITHOUT ROWID;
CREATE INDEX session_threads_thread ON session_threads (thread_id);

CREATE TABLE attention (
  seq INTEGER PRIMARY KEY,
  thread_id TEXT NOT NULL,
  kind TEXT NOT NULL,
  ref_id TEXT NOT NULL,
  title TEXT NOT NULL,
  text TEXT NOT NULL,
  at INTEGER NOT NULL,
  -- The name and id of the server that said it, when it is not this one.
  origin TEXT,
  origin_id TEXT,
  UNIQUE (kind, ref_id)
);

CREATE TABLE launches (
  command_id TEXT PRIMARY KEY,
  thread_id TEXT NOT NULL,
  project_id TEXT NOT NULL,
  status TEXT NOT NULL,
  title TEXT NOT NULL,
  worktree_path TEXT,
  branch TEXT,
  setup_committed INTEGER NOT NULL DEFAULT 0,
  thread_committed INTEGER NOT NULL DEFAULT 0,
  message_committed INTEGER NOT NULL DEFAULT 0,
  last_error TEXT,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
);

CREATE VIRTUAL TABLE search USING fts5 (
  text, content = '', contentless_delete = 1, tokenize = 'trigram remove_diacritics 1'
);
CREATE VIRTUAL TABLE search_cjk USING fts5 (
  text, content = '', contentless_delete = 1, tokenize = 'unicode61'
);

-- Single values of the store, such as the sequence up to which events were pruned.
CREATE TABLE meta (
  key TEXT PRIMARY KEY,
  value INTEGER NOT NULL
) WITHOUT ROWID;
";
