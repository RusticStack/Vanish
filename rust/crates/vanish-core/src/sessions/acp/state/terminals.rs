//! The only client terminal requests we accept are for the current Devin turn.

use super::{HashMap, Job, Place, State, Value, VecDeque, json};
use vanish_acp::{Cli, RuntimeMode, Terminal, TerminalCommand};
use vanish_contracts::ProviderInteractionMode;

const MAX_TERMINALS: usize = 16;

#[derive(Default)]
pub(super) struct Terminals {
    next: u64,
    running: HashMap<String, Terminal>,
    waiting: usize,
    // Devin can refer to a terminal in its last tool update after releasing it.
    released: VecDeque<(String, Terminal)>,
}

impl Terminals {
    pub(super) fn clear(&mut self) {
        self.running.clear();
        self.released.clear();
        self.waiting = 0;
    }

    pub(super) fn embed(&self, update: &mut Value) {
        let Some(blocks) = update.get_mut("content").and_then(Value::as_array_mut) else {
            return;
        };
        for block in blocks {
            if block["type"] != "terminal" {
                continue;
            }
            let Some(id) = block["terminalId"].as_str() else {
                continue;
            };
            let terminal = self.running.get(id).or_else(|| {
                self.released
                    .iter()
                    .find(|(key, _)| key == id)
                    .map(|(_, value)| value)
            });
            if let Some(terminal) = terminal {
                let mut output = terminal.output();
                *block = json!({"type":"content","content":{"type":"text","text":output["output"].take()}});
            }
        }
    }
}

impl State {
    fn terminal_error(&self, rpc: &Value, message: &'static str) {
        if let Some(agent) = &self.agent {
            let _ = agent.respond_error(rpc, -32010, message);
        }
    }

    fn accepts_commands(&self) -> bool {
        self.shared.cli() == Some(Cli::Devin)
            && self
                .turn
                .as_ref()
                .is_some_and(|turn| !turn.interrupted && !turn.is_settled())
            && self.runtime.interaction_mode == ProviderInteractionMode::Default
            && super::settings::check_cli_mode(
                Cli::Devin,
                &self.info,
                &self.policy,
                self.runtime.interaction_mode,
            )
            .is_ok()
    }

    pub(super) fn terminal(&mut self, rpc: Value, method: &str, params: Value) {
        let Some(turn) = self.active_turn() else {
            return self.terminal_error(&rpc, "No active turn");
        };
        if method == "terminal/create" {
            if !self.accepts_commands() {
                return self.terminal_error(&rpc, "This turn does not allow commands");
            }
            if self.turn.as_ref().is_some_and(|turn| {
                turn.pending
                    .values()
                    .filter(|p| p.terminal.is_some())
                    .count()
                    + self.terminals.running.len()
                    >= MAX_TERMINALS
            }) {
                return self.terminal_error(&rpc, "Release a terminal before opening another");
            }
            match TerminalCommand::parse(params, &self.cwd) {
                Ok(command) => self.request_terminal(rpc, command),
                Err(message) => self.terminal_error(&rpc, message),
            }
            return;
        }
        let id = params["terminalId"].as_str().unwrap_or_default();
        let Some(terminal) = self.terminals.running.get_mut(id) else {
            return self.terminal_error(&rpc, "Unknown terminal");
        };
        if method == "terminal/output" {
            let output = terminal.output();
            return self.respond(&rpc, output);
        }
        if self.terminals.waiting >= MAX_TERMINALS * 2 {
            return self.terminal_error(&rpc, "Too many pending terminal requests");
        }
        let status = match method {
            "terminal/wait_for_exit" => true,
            "terminal/release" | "terminal/kill" => {
                terminal.kill();
                false
            }
            _ => return self.terminal_error(&rpc, "Unknown terminal method"),
        };
        let wait = terminal.wait();
        if method == "terminal/release"
            && let Some(terminal) = self.terminals.running.remove(id)
        {
            self.terminals
                .released
                .push_front((id.to_owned(), terminal));
            self.terminals.released.truncate(4);
        }
        self.terminals.waiting += 1;
        self.spawn(async move {
            let result = wait.await;
            Box::new(move |state: &mut State| {
                if state.active_turn().as_ref() == Some(&turn) {
                    state.terminals.waiting = state.terminals.waiting.saturating_sub(1);
                    state.respond(&rpc, if status { result } else { json!({}) });
                }
            }) as Job
        });
    }

    fn request_terminal(&mut self, rpc: Value, command: TerminalCommand) {
        if self.policy.runtime_mode == RuntimeMode::FullAccess
            && self.info.current_mode().1 == Some("bypass")
        {
            return self.run_terminal(&rpc, Some(command));
        }
        let key = format!("terminal:{rpc}");
        self.ask(
            rpc.clone(),
            "terminal/create",
            move |turn, ids, session_id, now| {
                let ordinal = turn.asked(None, &key, now);
                let place = Place {
                    records: &turn.records,
                    session_id,
                    native_id: &key,
                    native_request_id: &key,
                    ordinal,
                    ids,
                    now,
                };
                let params = json!({"options":[
                    {"optionId":"run","kind":"allow_once"},
                    {"optionId":"decline","kind":"reject_once"}
                ]});
                let (id, mut pending, updates) =
                    place.approval(rpc, params, "execute", Some(command.prompt()))?;
                pending.terminal = Some(Box::new(command));
                Some((id, pending, updates))
            },
        );
    }

    pub(super) fn run_terminal(&mut self, rpc: &Value, command: Option<TerminalCommand>) {
        let Some(command) = command.filter(|_| self.accepts_commands()) else {
            return self.terminal_error(rpc, "Command declined");
        };
        let runtime = self
            .runtime
            .environment
            .iter()
            .map(|(key, value)| (key.clone(), value.expose().clone()))
            .collect();
        match command.start(
            &self.shared.config.launch,
            self.thread_id.as_str(),
            &runtime,
        ) {
            Ok(terminal) => {
                self.terminals.next += 1;
                let id = format!("terminal-{}", self.terminals.next);
                self.terminals.running.insert(id.clone(), terminal);
                self.respond(rpc, json!({"terminalId":id}));
            }
            Err(message) => self.terminal_error(rpc, message),
        }
    }
}
