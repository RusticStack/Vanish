//! Which devices a chat shows, from one state of the server to the next.

use vanish_contracts::{DeviceServiceState, DeviceSession};

/// A device that came to a chat after the first state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opened {
    pub device: String,
    /// An agent opened it, so the user has not seen it yet.
    pub by_agent: bool,
}

/// The devices of one chat.
#[derive(Debug, Default)]
pub struct Sessions {
    thread: String,
    known: Option<Vec<DeviceSession>>,
}

impl Sessions {
    #[must_use]
    pub fn new(thread: impl Into<String>) -> Self {
        Self {
            thread: thread.into(),
            known: None,
        }
    }

    /// The devices in the order they were opened.
    pub fn all(&self) -> impl Iterator<Item = &DeviceSession> {
        self.known.iter().flatten()
    }

    /// Takes a state. What is in the first one was there before and is not news; a device an agent
    /// opens again is, because the agent wants it to be seen.
    pub fn take(&mut self, state: &DeviceServiceState) -> Vec<Opened> {
        let here = |session: &&DeviceSession| session.thread_id.as_str() == self.thread;
        let now: Vec<DeviceSession> = state.sessions.iter().filter(here).cloned().collect();
        let opened = match &self.known {
            None => Vec::new(),
            Some(before) => now
                .iter()
                .filter(|session| {
                    let held = before
                        .iter()
                        .find(|held| held.device_id == session.device_id);
                    held.is_none_or(|held| session.by_agent && held.opened_at != session.opened_at)
                })
                .map(|session| Opened {
                    device: session.device_id.clone(),
                    by_agent: session.by_agent,
                })
                .collect(),
        };
        self.known = Some(now);
        opened
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn state(sessions: &[(&str, &str, &str, bool)]) -> DeviceServiceState {
        let sessions: Vec<Value> = sessions
            .iter()
            .map(|(thread, device, at, by_agent)| {
                json!({
                    "threadId": thread, "deviceId": device, "openedAt": at, "byAgent": by_agent,
                })
            })
            .collect();
        let state = json!({
            "revision": 1, "enabled": true, "agentAccessEnabled": true, "listed": true,
            "tools": { "adb": true, "emulator": true }, "devices": [], "sessions": sessions,
        });
        serde_json::from_value(state).unwrap()
    }

    #[test]
    fn only_what_comes_later_is_news() {
        let mut sessions = Sessions::new("a");
        let first = ("a", "Pixel", "1", true);
        assert_eq!(sessions.take(&state(&[first])), []);
        let phone = ("a", "R5", "2", false);
        let other = ("b", "Tablet", "2", true);
        let opened = |device: &str, by_agent| Opened {
            device: device.to_owned(),
            by_agent,
        };
        let news = sessions.take(&state(&[first, phone, other]));
        assert_eq!(news, [opened("R5", false)]);
        assert_eq!(sessions.all().count(), 2);
        // The user opens one that is there: nothing to show. An agent does: it is shown again.
        let again = [first, ("a", "R5", "3", false)];
        assert_eq!(sessions.take(&state(&again)), []);
        let again = [("a", "Pixel", "4", true), again[1]];
        assert_eq!(sessions.take(&state(&again)), [opened("Pixel", true)]);
        assert_eq!(sessions.take(&state(&[])), []);
        assert_eq!(sessions.all().count(), 0);
    }
}
