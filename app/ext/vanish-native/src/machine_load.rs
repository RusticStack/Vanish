//! How loaded the computers are, for the card beside a chat and the warning under the list.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use nsh_core::prelude::*;
use vanish_client::contracts::{
    HostResourcesInput, HostResourcesSnapshot, OrchestrationV2ForceStopThreadInput,
    OrchestrationV2ForceStopThreadResultOutcome as Outcome, ThreadId, methods,
};
use vanish_client::panel::machine::{self, Gauge, Hidden, Kind, Tone};
use vanish_client::{Changes, Phase, ServerKey};

use crate::live::{self, LiveValue};
use crate::sidebar::{millis, now, whole};
use crate::thread_panel::LimitTone;

/// Processors, memory or disk of a computer.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct LoadRow {
    /// Such as "Memory".
    pub label: String,
    /// Percent in use; null where it is not measured.
    pub used: Option<u32>,
    /// Null while work is not held up.
    pub tone: Option<LimitTone>,
    /// Such as "24.0 GB / 32.0 GB".
    pub value: String,
    /// What it means, in lines.
    pub hint: Vec<String>,
}

impl From<Gauge> for LoadRow {
    fn from(gauge: Gauge) -> Self {
        Self {
            label: gauge.label.to_owned(),
            used: gauge.used,
            tone: gauge.tone.map(|tone| match tone {
                Tone::Warning => LimitTone::Warning,
                Tone::Error => LimitTone::Error,
            }),
            value: gauge.value,
            hint: gauge.hint,
        }
    }
}

/// The load of one computer. It is measured when `measure` is called and not by itself.
#[class]
pub struct MachineLoad {
    _watch: Option<vanish_client::GaugeWatch>,
    server: ServerKey,
    sample: Rc<RefCell<Option<HostResourcesSnapshot>>>,
    rows: Rc<LiveValue<Vec<LoadRow>>>,
}

#[class]
impl MachineLoad {
    /// Follows the computer of a server.
    pub fn new(server: String) -> Self {
        let server = ServerKey::new(server);
        let sample = Rc::new(RefCell::new(None::<HostResourcesSnapshot>));
        let (touched, read, held) = (server.clone(), server.clone(), Rc::clone(&sample));
        let rows = LiveValue::new(
            move |changes: &Changes| {
                let server = changes.servers.get(&touched);
                server.is_some_and(|server| server.connection || server.config)
            },
            move |client| {
                let server = client.server(&read);
                let Some(server) =
                    server.filter(|server| server.connection.phase == Phase::Connected)
                else {
                    // Measured before, it is old once the server is back.
                    held.replace(None);
                    return Vec::new();
                };
                let config = server.config.as_ref();
                let pressure = config.and_then(|config| config.host_pressure.as_ref());
                held.borrow().as_ref().map_or_else(Vec::new, |sample| {
                    let gauges = machine::gauges(sample, pressure);
                    gauges.into_iter().map(Into::into).collect()
                })
            },
        );
        Self {
            _watch: live::client().map(|client| client.watch_gauge(server.clone())),
            server,
            sample,
            rows: Rc::new(rows),
        }
    }

    /// The rows, empty before the first measurement and without a connection.
    pub fn now(&self) -> Vec<LoadRow> {
        self.rows.now()
    }

    /// Hears every later state.
    pub fn on_change(&self, #[args(rows)] listener: Callback<Vec<LoadRow>>) -> Stop {
        self.rows.on_change(listener)
    }

    /// Measures once.
    pub fn measure(&self) {
        let Some(client) = live::client() else {
            return;
        };
        let asked = client.call::<methods::ServerGetHostResources>(
            self.server.clone(),
            &HostResourcesInput::default(),
        );
        let (sample, rows) = (Rc::clone(&self.sample), Rc::clone(&self.rows));
        drop(live::keep_running(async move {
            // When it fails, the rows stay until the next time.
            if let Ok(measured) = asked.await {
                sample.replace(Some(measured));
                rows.refresh();
            }
        }));
    }
}

/// What a computer is short of.
#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum Shortage {
    Memory,
    Disk,
    Cpu,
    Io,
}

/// A warning that is hidden on this device.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct HiddenWarning {
    /// The server of the computer.
    pub server: String,
    /// What it was short of.
    pub kind: Shortage,
    /// The start of that problem.
    pub since: Option<f64>,
    /// When it may show again; null when the problem has to end first.
    pub until: Option<f64>,
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]
impl HiddenWarning {
    fn read(self) -> Hidden {
        Hidden {
            server: ServerKey::new(self.server),
            kind: match self.kind {
                Shortage::Memory => Kind::Memory,
                Shortage::Disk => Kind::Disk,
                Shortage::Cpu => Kind::Cpu,
                Shortage::Io => Kind::Io,
            },
            since: self.since.map(|since| since as u64),
            until: self.until.map(whole),
        }
    }

    fn write(hidden: &Hidden) -> Self {
        Self {
            server: hidden.server.to_string(),
            kind: match hidden.kind {
                Kind::Memory => Shortage::Memory,
                Kind::Disk => Shortage::Disk,
                Kind::Cpu => Shortage::Cpu,
                Kind::Io => Shortage::Io,
            },
            since: hidden.since.map(|since| since as f64),
            until: hidden.until.map(millis),
        }
    }
}

/// One problem and what it means.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct WarningProblem {
    /// Such as "Low on memory".
    pub title: String,
    /// What it does to agents and what helps.
    pub text: String,
}

/// One of the largest agents of a computer.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct WarningAgent {
    /// Its chat; null for a process that several chats share.
    pub thread: Option<String>,
    /// The chat's title.
    pub name: String,
    /// Such as "4.20 GB".
    pub usage: String,
}

/// A computer that needs attention.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct WarningMachine {
    /// Its server.
    pub server: String,
    /// Its name.
    pub label: String,
    /// Everything it is short of.
    pub problems: String,
    /// The largest first.
    pub agents: Vec<WarningAgent>,
}

/// What the notice about the computers says.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct MachineWarning {
    /// In one line.
    pub title: String,
    /// Each problem once.
    pub problems: Vec<WarningProblem>,
    /// The computers.
    pub machines: Vec<WarningMachine>,
    /// It can be hidden until the problem ends.
    pub ends: bool,
}

/// A chat whose agent is among the largest on a computer that is short.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct HeavyThread {
    /// The server.
    pub server: String,
    /// The chat.
    pub thread: String,
    /// What to say about it.
    pub note: String,
}

/// What came of ending an agent, when there is something to say.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ForcedStop {
    /// In one line.
    pub title: String,
    /// What to do about it.
    pub text: Option<String>,
}

fn warning(warning: machine::Warning) -> MachineWarning {
    let agent = |agent: machine::Agent| WarningAgent {
        thread: agent.thread,
        name: agent.name,
        usage: agent.usage,
    };
    MachineWarning {
        title: warning.title,
        problems: warning
            .problems
            .into_iter()
            .map(|problem| WarningProblem {
                title: problem.title,
                text: problem.text,
            })
            .collect(),
        machines: warning
            .machines
            .into_iter()
            .map(|machine| WarningMachine {
                server: machine.server.to_string(),
                label: machine.label,
                problems: machine.problems,
                agents: machine.agents.into_iter().map(agent).collect(),
            })
            .collect(),
        ends: warning.ends,
    }
}

fn touches(changes: &Changes) -> bool {
    let server = |server: &vanish_client::ServerChanges| {
        // Titles are read again when the list comes, not with every title.
        server.config || server.connection || server.chats_reset
    };
    changes.server_list || changes.servers.values().any(server)
}

thread_local! {
    static HIDDEN: RefCell<Vec<Hidden>> = const { RefCell::new(Vec::new()) };
    /// When the notice was made.
    static SEEN: Cell<i64> = const { Cell::new(0) };
    static WARNING: LiveValue<Option<MachineWarning>> = LiveValue::new(touches, |client| {
        SEEN.set(now());
        HIDDEN.with_borrow(|hidden| machine::warning(&client.servers(), hidden, SEEN.get())).map(warning)
    });
    static HEAVY: LiveValue<Vec<HeavyThread>> = LiveValue::new(touches, |client| {
        let heavy = machine::heavy(&client.servers());
        heavy
            .into_iter()
            .map(|(chat, note)| HeavyThread {
                server: chat.server.to_string(),
                thread: chat.thread.to_string(),
                note,
            })
            .collect()
    });
}

/// The notice about computers that are short of memory, disk or processors.
#[module]
pub struct MachineWarnings;

#[module]
impl MachineWarnings {
    /// Null while all is well.
    pub fn now() -> Option<MachineWarning> {
        WARNING.with(LiveValue::now)
    }

    /// Hears every later notice.
    pub fn on_change(#[args(warning)] listener: Callback<Option<MachineWarning>>) -> Stop {
        WARNING.with(|warning| warning.on_change(listener))
    }

    /// The chats with the largest agents there.
    pub fn heavy() -> Vec<HeavyThread> {
        HEAVY.with(LiveValue::now)
    }

    /// Hears every later list of them.
    pub fn on_heavy(#[args(threads)] listener: Callback<Vec<HeavyThread>>) -> Stop {
        HEAVY.with(|heavy| heavy.on_change(listener))
    }

    /// Takes over what this device remembers as hidden.
    pub fn set_hidden(hidden: Vec<HiddenWarning>) {
        HIDDEN.set(hidden.into_iter().map(HiddenWarning::read).collect());
        WARNING.with(LiveValue::refresh);
    }

    /// Hides what shows now until a time, or without one until the problem ends, and gives
    /// everything hidden, to be kept on this device.
    pub fn hide(until: Option<f64>) -> Vec<HiddenWarning> {
        if let Some(client) = live::client() {
            let hidden = HIDDEN.take();
            let servers = client.servers();
            let until = until.map(whole);
            HIDDEN.set(machine::hide(&servers, &hidden, SEEN.get(), now(), until));
            WARNING.with(LiveValue::refresh);
        }
        HIDDEN.with_borrow(|hidden| hidden.iter().map(HiddenWarning::write).collect())
    }

    /// Looks again, because a time has come.
    pub fn tick() {
        WARNING.with(LiveValue::refresh);
    }

    /// Ends the agent of a chat that no longer answers.
    pub async fn force_stop(server: String, thread: String) -> Result<Option<ForcedStop>, String> {
        let input = OrchestrationV2ForceStopThreadInput {
            thread_id: ThreadId::new(thread).map_err(|error| error.to_string())?,
            run_id: None,
        };
        let done = live::command(|client| {
            client.call::<methods::ForceStopThread>(ServerKey::new(server), &input)
        })
        .await?;
        Ok(match done.outcome {
            Outcome::Killed | Outcome::Released => None,
            Outcome::Releasing => Some(ForcedStop {
                title: "Turn stopped; the agent is still shutting down".into(),
                text: None,
            }),
            Outcome::Shared => Some(ForcedStop {
                title: "Turn stopped; the agent process kept running".into(),
                text: Some(match done.shared_with_thread_ids.len() {
                    0 => "It is shared with other working threads. Stop those to free it.".into(),
                    1 => "It is shared with 1 working thread. Stop that thread to free it.".into(),
                    others => format!(
                        "It is shared with {others} working threads. Stop those to free it."
                    ),
                }),
            }),
        })
    }
}
