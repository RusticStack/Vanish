use super::*;

use serde_json::json;
use vanish_contracts::DateTimeUtc;
use vanish_db::Database;

use crate::store::Store;
use crate::store::moved::{MovedChat, MovedMessage};

#[tokio::test]
async fn walking_a_long_chat_seeks_to_each_page_without_losing_a_boundary()
-> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let store = Store::open(Database::open(dir.path().join("store.sqlite"))?).await?;
    let now = DateTimeUtc::default();
    let chat = MovedChat {
        create: serde_json::from_value(json!({
            "type": "thread.create", "createdBy": "user", "creationSource": "server",
            "commandId": "create-thread", "threadId": "thread", "projectId": "project",
            "title": "Long chat", "worktreePath": "chat checkout", "branch": null,
            "modelSelection": { "instanceId": "replay", "model": "default" },
            "runtimeMode": "full-access", "interactionMode": "default"
        }))?,
        continuation: serde_json::from_value(json!({
            "sender": { "environmentId": "other", "threadId": "elsewhere", "title": "Old" },
            "text": "Continue", "instanceId": "replay"
        }))?,
        subagent_branches: Vec::new(),
        messages: (0..228)
            .map(|row| MovedMessage {
                from_user: row % 2 == 0,
                text: row.to_string(),
                created_at: now,
                attachments: vec![],
            })
            .collect(),
    };
    let id = chat.create.thread_id.clone();
    store.transact(move |tx| tx.import_moved(chat, now)).await?;
    store
        .read(move |conn| {
            let first = crate::read::bounded_snapshot(conn, &id, true)?.unwrap();
            let mut next = first.history_cursor.flatten();
            let mut reference = Vec::new();
            local(conn, &id, false, &Shown::Local, |_| true, &mut reference)?;
            let mut end = reference.len() - first.projection.visible_turn_items.len();
            let mut pages = 0;
            while let Some(encoded) = next {
                let cursor = Cursor::decode(&encoded)?;
                let window = local_history(conn, &id, &cursor)?.unwrap();
                assert!(window.len() <= 82, "40 pairs, an anchor and a look-behind");
                let page = history_page(conn, &id, &encoded)?;
                if pages == 0 {
                    // A rewind or an item moved within its run can invalidate the saved ordinal.
                    let mut moved = cursor.clone();
                    moved.o = Some(0);
                    assert!(local_history(conn, &id, &moved)?.is_none());
                    let fallback = history_page(conn, &id, &moved.encode()?)?;
                    assert_eq!(fallback.items, page.items);
                    assert_eq!(fallback.has_more_history, page.has_more_history);
                    let from_full = fallback.next_cursor.unwrap();
                    let from_window = page.next_cursor.as_ref().unwrap();
                    assert_eq!(
                        history_page(conn, &id, &from_full)?,
                        history_page(conn, &id, from_window)?
                    );
                }
                assert_eq!(page.items.len(), end.min(80));
                let start = end - page.items.len();
                for (position, row) in page.items.iter().enumerate() {
                    assert_eq!(row.position, position as u64);
                    assert_eq!(row.source_item_id.as_str(), reference[start + position].id);
                }
                assert_eq!(page.has_more_history, start != 0);
                assert_eq!(page.next_cursor.is_some(), start != 0);
                assert!(page.has_earlier_user_message.is_none());
                next = page.next_cursor;
                end = start;
                pages += 1;
            }
            assert_eq!(end, 0);
            assert_eq!(pages, 3);
            Ok(())
        })
        .await?;
    Ok(())
}
