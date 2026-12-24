//! Answers to an agent's requests, each sent exactly once.
//!
//! An answer keeps its command id for as long as it is unknown whether the server has it, so
//! sending it again after a lost connection cannot answer twice.

use std::collections::HashMap;

use serde_json::Value;

use crate::{CommandError, Id};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    /// On its way, or taken by the server and not yet seen in the chat.
    Answered,
    /// It is unknown whether the server has it.
    Lost,
}

#[derive(Debug, Clone)]
struct Entry {
    command: Id,
    /// What was answered. `None` for a secret: it is kept nowhere.
    answer: Option<Value>,
    state: State,
}

/// The answers given in one chat that the server has not confirmed yet.
#[derive(Debug, Clone, Default)]
pub struct AnswerBook {
    entries: HashMap<Id, Entry>,
}

impl AnswerBook {
    /// The id to send an answer with. `None` when an answer is on its way already.
    pub fn begin(&mut self, request: &str, answer: Option<Value>) -> Option<Id> {
        let command = match self.entries.get(request) {
            Some(entry) if entry.state == State::Answered => return None,
            // The same words as before may have arrived: only their id says so.
            Some(entry) if entry.answer.is_some() && entry.answer == answer => {
                entry.command.clone()
            }
            _ => crate::new_id(),
        };
        self.entries.insert(
            request.into(),
            Entry {
                command: command.clone(),
                answer,
                state: State::Answered,
            },
        );
        Some(command)
    }

    /// Takes the outcome of the answer sent with `command`.
    pub fn finish<T>(&mut self, request: &str, command: &str, outcome: &Result<T, CommandError>) {
        let Some(entry) = self
            .entries
            .get_mut(request)
            .filter(|entry| *entry.command == *command)
        else {
            return;
        };
        match outcome {
            Ok(_) => {}
            Err(CommandError::Refused { .. }) => {
                self.entries.remove(request);
            }
            Err(_) => entry.state = State::Lost,
        }
    }

    /// Whether a request is answered as far as the user is concerned.
    #[must_use]
    pub fn hides(&self, request: &str) -> bool {
        self.entries
            .get(request)
            .is_some_and(|entry| entry.state == State::Answered)
    }

    /// Forgets the answers to requests that the chat no longer waits on.
    pub fn settle(&mut self, waiting: impl Fn(&str) -> bool) {
        self.entries.retain(|request, _| waiting(request));
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn refused() -> Result<(), CommandError> {
        Err(CommandError::Refused {
            tag: Some("OrchestrationV2CommandInvariantError".to_owned()),
            message: "The request is closed.".to_owned(),
        })
    }

    #[test]
    fn a_lost_answer_goes_out_again_as_the_same_command() {
        let mut book = AnswerBook::default();
        let first = book.begin("r", Some(json!("accept"))).unwrap();
        assert!(book.hides("r"));
        assert_eq!(book.begin("r", Some(json!("accept"))), None);

        book.finish("r", &first, &Err::<(), _>(CommandError::ConnectionLost));
        assert!(!book.hides("r"));
        assert_eq!(book.begin("r", Some(json!("accept"))), Some(first.clone()));

        book.finish("r", &first, &Err::<(), _>(CommandError::ConnectionLost));
        assert_ne!(book.begin("r", Some(json!("decline"))), Some(first));
    }

    #[test]
    fn a_taken_answer_stays_away_until_the_chat_shows_it_and_a_refused_one_returns() {
        let mut book = AnswerBook::default();
        let id = book.begin("r", Some(json!("accept"))).unwrap();
        book.finish("r", &id, &Ok(()));
        book.settle(|request| request == "r");
        assert!(book.hides("r"));
        book.settle(|_| false);
        assert!(book.is_empty());

        let id = book.begin("r", Some(json!("accept"))).unwrap();
        book.finish("r", &id, &refused());
        assert!(!book.hides("r"));
        assert_ne!(book.begin("r", Some(json!("accept"))), Some(id));
    }

    #[test]
    fn a_secret_is_not_kept_and_never_takes_an_old_id() {
        let mut book = AnswerBook::default();
        let id = book.begin("r", None).unwrap();
        book.finish("r", &id, &Err::<(), _>(CommandError::ConnectionLost));
        assert_ne!(book.begin("r", None), Some(id));
    }
}
