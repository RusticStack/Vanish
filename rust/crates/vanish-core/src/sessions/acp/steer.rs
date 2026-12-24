//! Where a reply ends when a second prompt steers the turn.
//!
//! `agy` ends every reply with a `usage_update`. A prompt sent while a reply is in flight is
//! answered in the next one, still within the turn, so the answer before it must stand for
//! itself and the message goes between the two.

use vanish_contracts::MessageId;

/// A message sent into the turn that no reply answers yet.
#[derive(Debug)]
pub(super) struct Pending {
    pub message_id: MessageId,
}

/// What an update of the agent is, as far as replies are concerned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Output {
    Message,
    Thought,
    /// A call that is new, not one already shown.
    Tool,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Action {
    None,
    /// The reply ended while messages wait: the next output answers them.
    MarkReply,
    /// The reply to the waiting messages begins.
    Release,
    /// The last answer stands for itself.
    FinishReply,
    /// It does so if it is more than narration.
    FinishSubstantive,
}

/// How a new message fits in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Queued {
    /// The answer before it is complete.
    FinishReply,
    /// It waits for the running reply to end.
    Wait,
    /// The next output answers it.
    Next,
}

#[derive(Debug, Default)]
pub(super) struct Steering {
    pub pending: Vec<Pending>,
    /// Set when a reply ended while messages wait; true when it had text.
    pub reply_before: Option<bool>,
    reply_open: bool,
    /// The first reply after a message that ends in text answers it; later tool calls must not
    /// hide it.
    answering: bool,
    ends_in_text: bool,
    /// That answer is final already.
    answered: bool,
    /// The `usage_update` comes before the tool calls of its own step, so a reply that ended in
    /// text is complete only once the next step starts without one.
    awaits_own_tool: bool,
}

impl Steering {
    pub(super) fn queued(&mut self, prompt_answered: bool, has_reply: bool) -> Queued {
        if !self.reply_open && self.pending.is_empty() && (has_reply || self.answered) {
            self.answering = true;
            return Queued::FinishReply;
        }
        if self.reply_open || !self.pending.is_empty() || !prompt_answered {
            return Queued::Wait;
        }
        self.answering = true;
        Queued::Next
    }

    pub(super) fn reply_ended(&mut self) -> Action {
        self.reply_open = false;
        let answered = std::mem::take(&mut self.ends_in_text);
        let previous_complete = self.awaits_own_tool && !answered;
        self.awaits_own_tool = answered;
        if !self.pending.is_empty() {
            return Action::MarkReply;
        }
        if previous_complete {
            return Action::FinishSubstantive;
        }
        if !self.answering || !answered {
            return Action::None;
        }
        self.answering = false;
        self.answered = true;
        Action::FinishReply
    }

    pub(super) fn output(&mut self, output: Output) -> Action {
        self.reply_open = true;
        self.answered = false;
        match output {
            Output::Message => self.ends_in_text = true,
            Output::Tool => self.ends_in_text = false,
            Output::Thought | Output::Other => {}
        }
        let previous_complete = std::mem::take(&mut self.awaits_own_tool)
            && matches!(output, Output::Message | Output::Thought);
        if self.releases() {
            Action::Release
        } else if previous_complete {
            Action::FinishSubstantive
        } else {
            Action::None
        }
    }

    /// The agent asks something. True when the reply to the waiting messages began with it.
    pub(super) fn asked(&mut self) -> bool {
        self.reply_open = true;
        self.answered = false;
        self.awaits_own_tool = false;
        self.releases()
    }

    /// The agent goes on after an answer.
    pub(super) fn resumed(&mut self) {
        self.reply_open = true;
        self.answered = false;
    }

    fn releases(&mut self) -> bool {
        let releases = self.reply_before.is_some() && !self.pending.is_empty();
        self.answering |= releases;
        releases
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn waiting() -> Pending {
        Pending {
            message_id: MessageId::new("message:1").unwrap(),
        }
    }

    #[test]
    fn a_message_during_a_reply_is_answered_by_the_next_one() {
        let mut steering = Steering::default();
        assert_eq!(steering.output(Output::Message), Action::None);
        assert_eq!(steering.queued(false, true), Queued::Wait);
        steering.pending.push(waiting());
        assert_eq!(steering.output(Output::Message), Action::None);
        assert_eq!(steering.reply_ended(), Action::MarkReply);
        steering.reply_before = Some(true);
        assert_eq!(steering.output(Output::Thought), Action::Release);
        steering.pending.clear();
        steering.reply_before = None;
        assert_eq!(steering.output(Output::Message), Action::None);
        assert_eq!(steering.reply_ended(), Action::FinishReply);
        // The answer is final, so a message after it needs nothing marked again.
        assert_eq!(steering.queued(true, false), Queued::FinishReply);
    }

    #[test]
    fn an_answer_followed_by_a_new_step_without_its_tool_is_complete() {
        let mut steering = Steering::default();
        steering.output(Output::Message);
        assert_eq!(steering.reply_ended(), Action::None);
        assert_eq!(steering.output(Output::Thought), Action::FinishSubstantive);
        steering.output(Output::Message);
        steering.reply_ended();
        assert_eq!(steering.output(Output::Tool), Action::None);
    }
}
