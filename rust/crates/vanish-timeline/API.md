# vanish-timeline API

One `Timeline` per open chat. It owns the turn items and keeps `rows()`, the flat list the chat view draws.

## Feeding it

| call | when |
| --- | --- |
| `Timeline::new(Settings) -> Result<Timeline, TimelineError>` | open a chat (bad time zone is the only error) |
| `load(items, ChatContext)` / `load_projection(&projection)` | thread snapshot |
| `upsert_item(item)`, `remove_item(id)` | a turn item changed |
| `append_text(item_id, chunk)` | streamed text (answer, reasoning, plan); use the delta's `mirror_item_id` for message and plan targets |
| `set_context(ChatContext)` | runs, attempts, nodes, plans, checkpoints, requests or provider threads changed |
| `change_context(\|context\| …)` | the same, when the caller knows which tables differ |
| `set_client(ClientState)`, `set_view(View)`, `set_settings(Settings)` | send state, what is open, settings |

Every call returns `Update { removed, inserted, changed, appended }`. Apply in this order: delete the old
indices in `removed` (descending), insert the new rows at the `inserted` indices (ascending), replace the rows at
`changed`. `appended` is the index in `changed` of a message whose text only grew by the chunk.

Several changes at once: `let batch = timeline.begin()`, the calls, `timeline.finish(batch)`. They share one walk over
the chat, and only `finish` returns the `Update`. Setting what is already set does nothing.

## Rows

`Row { key, continues_work_log, history_end_ordinal, kind }`. `key` is stable and unique; rows are `Arc`, so an
unchanged row is the same pointer. Times are epoch ms plus ready strings; `Text` is `Arc<str>`.

| kind | fields |
| --- | --- |
| Message | role, text() (Markdown), source (attachments, context), streaming, created_at, updated_at, time, author, delivery, steer, show_assistant_meta, assistant_meta_below, suppress_empty_response, show_copy_button, copy_streaming, revert_turn_count, grouped_with_next/previous, continues_steer |
| AssistantMeta | source, time, show_copy_button, copy_streaming |
| Work | entries, expanded_tool_group, display_label (replaces the only entry's label) |
| WorkLive | entry, label, entries, group_id, expanded, active, thought |
| WorkToggle | group_id, run_id, hidden_count, expanded, summary, summary_kind, icon (the integration's own, JSON), surface, tool_source, has_failure |
| Thinking | label (None: plain thinking), group_id, expanded |
| Working | started_at (tick from it), agents{running, group_id, expanded}, compacting |
| ViewedImages | [path, pending, dimensions] |
| TurnFold | fold_id, label ("Worked for 2m 5s"), expanded, running_agents, deferred_work_item_ids |
| AttemptFold | run_id, attempt_id, label, expanded, deferred_work_item_ids |
| Compaction | label, token_counts, active, title, compacted, failed, failure, run_id |
| Event | source (fork, handoff, interrupt, subagent, secret/link/handoff request, thread), label, subagents, agent_disclosure{group_id, count, expanded}, resource_summary, stopped_by |
| ProposedPlan | source (markdown), plan_id, status, created_at, time |
| HtmlRender | attachment_id, title, height, heights |
| SentMessage | text |
| McpApp | source_thread_id, item_id, revision, app (JSON reference) |
| WorktreeSetup | snapshot, embedded |

`WorkEntry { id, label, link, icon, tool_icon, tone, status, failed, tool_like, expandable, created_at, surface, tool_source, files,
question (answered question card), source }`. The expanded body of a line is `timeline.entry_detail(&entry)`.

## Toggles

Put the id in `View` and call `set_view`: `TurnFold.fold_id` in `expanded_run_ids`; `AttemptFold.attempt_id` in
`expanded_attempt_ids`; any `group_id` in `expanded_group_ids`.

## What the client tells it

`ClientState`: `sending`, `compacting`, `send_started_at`, `can_rollback`, `subagent_requests` (child threads waiting
for the user), `history_gaps`, `worktree_setup`, `optimistic_messages` (sent, not yet recorded; each is the
user-message item it will become).

## Other questions

- `turn_diffs()` files and +/- per turn, `latest_task_list()`, `background_work()` (with `link` on a pull request
  watch), `working()`.
- `link` is the pull request on GitHub, on the rows about watching or linking one and on the wakes it caused. There
  are no pull request or issue pages; nothing else opens one.
- `fold_containing(item_id) -> Option<FoldRef>`: open it to reveal a search hit.
- `entry_detail(&entry)`: the text of an opened work line.
- `item_count()`, `item(item_id)`: what it holds. `rewind_target(revert_turn_count)`: the checkpoint scope and id a
  rewind restores.
- `format_time(ms)`, `format_day_aware_time(ms, now)`, `format_time_with_date(ms)`, `format_duration(ms)`.

Every row's `history_end_ordinal` is the value history paging uses. Event rows carry their item in `source`; only
`label` is worded here (title, interrupt message or subagent prompt), the card's other wording is the screen's.
