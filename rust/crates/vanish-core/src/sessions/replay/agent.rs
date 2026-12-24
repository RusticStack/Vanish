//! The agent itself: the other end of an ACP connection, in this process.

use std::collections::VecDeque;
use std::time::Duration;

use super::scenes::{End, Line, SCENES, Scene, Step, Turn, first_chunk};
use crate::ids::uuid_v4;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream};
use tokio::time::{Instant, sleep_until};

const INVALID_PARAMS: i64 = -32602;
const METHOD_NOT_FOUND: i64 = -32601;
const INTERNAL: i64 = -32603;

/// Answers until the other end is gone.
pub(super) async fn run(stream: DuplexStream, longest_pause: Option<Duration>) {
    let (read, mut write) = tokio::io::split(stream);
    let mut lines = BufReader::new(read).lines();
    let mut player = Player::new(longest_pause);
    loop {
        let due = player.due;
        tokio::select! {
            line = lines.next_line() => match line {
                Ok(Some(line)) => player.take(&line),
                Ok(None) | Err(_) => return,
            },
            () = sleep_until(due.unwrap_or_else(Instant::now)), if due.is_some() => player.play(),
        }
        for frame in std::mem::take(&mut player.out) {
            if write
                .write_all(format!("{frame}\n").as_bytes())
                .await
                .is_err()
            {
                return;
            }
        }
    }
}

/// A question the user has not answered.
struct Asked {
    id: String,
    /// For a permission: the tool, and the options that say no.
    tool: Option<(String, Vec<String>)>,
}

/// One session: the bridge starts an agent for each.
struct Player {
    longest_pause: Option<Duration>,
    session_id: String,
    cwd: String,
    scene: &'static Scene,
    /// Prompts since the scene was chosen.
    played: usize,
    /// The turn that is played; its steps are in `steps`.
    turn: Option<Turn>,
    steps: VecDeque<Step>,
    /// The prompts to answer when the turn ends: the first one and what was sent during it.
    prompts: Vec<Value>,
    /// What the user wrote for this turn.
    message: String,
    /// Makes the ids of a turn's tools its own: every message can play the same turn.
    key: String,
    asked: Option<Asked>,
    questions: u64,
    due: Option<Instant>,
    out: Vec<Value>,
}

impl Player {
    fn new(longest_pause: Option<Duration>) -> Self {
        Self {
            longest_pause,
            session_id: String::new(),
            cwd: String::new(),
            scene: &SCENES[0],
            played: 0,
            turn: None,
            steps: VecDeque::new(),
            prompts: Vec::new(),
            message: String::new(),
            key: String::new(),
            asked: None,
            questions: 0,
            due: None,
            out: Vec::new(),
        }
    }

    fn take(&mut self, line: &str) {
        let Ok(message) = serde_json::from_str::<Value>(line) else {
            tracing::warn!("the replay agent ignored a line that is not JSON");
            return;
        };
        let id = &message["id"];
        let Some(method) = message["method"].as_str() else {
            self.answered(id, &message["result"]);
            return;
        };
        if id.is_null() {
            if method == "session/cancel" && self.turn.is_some() {
                self.end(&End::Stopped("cancelled".into()));
                self.steps.clear();
            }
            return;
        }
        if method == "session/prompt" {
            self.prompt(id.clone(), &message["params"]["prompt"]);
            return;
        }
        let reply = match self.request(method, &message["params"]) {
            Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
            Err(error) => json!({"jsonrpc": "2.0", "id": id, "error": error}),
        };
        self.out.push(reply);
    }

    fn request(&mut self, method: &str, params: &Value) -> Result<Value, Value> {
        match method {
            "initialize" => Ok(json!({
                "protocolVersion": 1,
                "agentCapabilities": {
                    "loadSession": true,
                    "promptCapabilities": {"image": false, "audio": true, "embeddedContext": true},
                    "sessionCapabilities": {"resume": {}, "close": {}},
                },
                "authMethods": [],
                "agentInfo": {"name": "vanish-replay", "version": env!("CARGO_PKG_VERSION")},
            })),
            "session/new" | "session/load" | "session/resume" => {
                self.session_id = match params["sessionId"].as_str() {
                    // The chat has the history already.
                    Some(id) => id.to_owned(),
                    None => uuid_v4(),
                };
                self.cwd = params["cwd"].as_str().unwrap_or_default().to_owned();
                Ok(json!({"sessionId": self.session_id, "configOptions": self.options()}))
            }
            "session/set_config_option" => {
                if params["configId"] == "model" {
                    self.choose(&params["value"])?;
                }
                Ok(json!({"configOptions": self.options()}))
            }
            "session/set_mode" | "session/close" | "authenticate" => Ok(json!({})),
            _ => Err(json!({
                "code": METHOD_NOT_FOUND,
                "message": format!("Method not found: {method}"),
            })),
        }
    }

    fn options(&self) -> Value {
        let scenes: Vec<Value> = SCENES
            .iter()
            .map(|scene| json!({"value": scene.id, "name": scene.name}))
            .collect();
        json!([{
            "id": "model",
            "name": "Model",
            "category": "model",
            "type": "select",
            "currentValue": self.scene.id,
            "options": scenes,
        }])
    }

    fn choose(&mut self, id: &Value) -> Result<(), Value> {
        let Some(scene) = SCENES.iter().find(|scene| scene.id == *id) else {
            let id = id.as_str().unwrap_or_default();
            return Err(json!({
                "code": INVALID_PARAMS,
                "message": format!("Unknown replay scenario {id}"),
            }));
        };
        if scene.id != self.scene.id {
            self.scene = scene;
            self.played = 0;
        }
        Ok(())
    }

    fn prompt(&mut self, id: Value, blocks: &Value) {
        self.prompts.push(id);
        // Sent during a turn: the reply that is being written stands for both.
        if self.turn.is_some() {
            return;
        }
        self.message = user_text(blocks);
        let mut turns = self.scene.turns();
        let at = self.played % turns.len().max(1);
        self.played += 1;
        self.key = uuid_v4();
        if at < turns.len() {
            let mut turn = turns.swap_remove(at);
            self.steps = std::mem::take(&mut turn.steps);
            self.turn = Some(turn);
            self.schedule();
        } else {
            self.end(&End::Stopped("end_turn".into()));
        }
    }

    /// Sets when to go on.
    fn schedule(&mut self) {
        let pause = match self.steps.front() {
            Some(step) => step.pause,
            None if self.turn.is_some() => Duration::ZERO,
            None => {
                self.due = None;
                return;
            }
        };
        let pause = self
            .longest_pause
            .map_or(pause, |longest| pause.min(longest));
        self.due = Some(Instant::now() + pause);
    }

    fn play(&mut self) {
        match self.steps.pop_front() {
            Some(step) => match step.line {
                Line::Update(update) => {
                    let (update, rest) = first_chunk(update);
                    if let Some(rest) = rest {
                        self.steps.push_front(rest);
                    }
                    let update = self.live(update);
                    self.update(&update);
                }
                Line::Ask(method, params) => {
                    self.ask(&method, params);
                    return;
                }
            },
            None => {
                if let Some(turn) = self.turn.as_mut() {
                    let end = turn.end.clone();
                    self.steps = std::mem::take(&mut turn.after);
                    self.end(&end);
                }
            }
        }
        self.schedule();
    }

    fn update(&mut self, update: &Value) {
        self.out.push(json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {"sessionId": self.session_id, "update": update},
        }));
    }

    fn ask(&mut self, method: &str, params: Value) {
        self.questions += 1;
        let id = format!("question-{}", self.questions);
        let mut params = self.live(params);
        params["sessionId"] = self.session_id.as_str().into();
        self.out
            .push(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        let tool = params["toolCall"]["toolCallId"].as_str().map(|tool| {
            let no = params["options"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|option| {
                    option["kind"]
                        .as_str()
                        .is_some_and(|kind| kind.starts_with("reject"))
                })
                .filter_map(|option| option["optionId"].as_str().map(str::to_owned))
                .collect();
            (tool.to_owned(), no)
        });
        self.asked = Some(Asked { id, tool });
        self.due = None;
    }

    fn answered(&mut self, id: &Value, answer: &Value) {
        let Some(asked) = self.asked.take_if(|asked| *id == *asked.id) else {
            return;
        };
        let outcome = &answer["outcome"];
        if outcome["outcome"] == "cancelled" {
            self.end(&End::Stopped("cancelled".into()));
            self.steps.clear();
            return;
        }
        let refused = asked.tool.filter(|(_, no)| {
            outcome["outcome"] != "selected"
                || no.iter().any(|option| outcome["optionId"] == **option)
        });
        if let Some((tool, _)) = refused {
            // The recording only knows what happens after a yes.
            let update = json!({
                "sessionUpdate": "tool_call_update",
                "toolCallId": tool,
                "status": "failed",
            });
            self.update(&update);
            self.steps.clear();
            self.end(&End::Stopped("end_turn".into()));
            return;
        }
        self.schedule();
    }

    /// Answers the prompts. What is left in `steps` is played on.
    fn end(&mut self, end: &End) {
        self.turn = None;
        self.asked = None;
        self.due = None;
        for id in std::mem::take(&mut self.prompts) {
            self.out.push(match end {
                End::Stopped(reason) => {
                    json!({"jsonrpc": "2.0", "id": id, "result": {"stopReason": reason}})
                }
                End::Failed(message) => json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": {"code": INTERNAL, "message": message},
                }),
            });
        }
    }

    /// Fills in the workspace, the user's message and this turn's tool ids.
    fn live(&self, value: Value) -> Value {
        match value {
            Value::String(text) => text
                .replace("<workspace>", &self.cwd)
                .replace("<message>", &self.message)
                .into(),
            Value::Array(items) => items.into_iter().map(|item| self.live(item)).collect(),
            Value::Object(map) => Value::Object(
                map.into_iter()
                    .map(|(name, value)| {
                        let value = match value {
                            Value::String(id) if name == "toolCallId" => {
                                format!("{}-{id}", self.key).into()
                            }
                            value => self.live(value),
                        };
                        (name, value)
                    })
                    .collect(),
            ),
            value => value,
        }
    }
}

/// The user's own words in a prompt. The first one of a session comes with instructions.
fn user_text(blocks: &Value) -> String {
    let texts = || {
        blocks
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|block| block["text"].as_str())
    };
    let request = texts().find_map(|text| {
        let (_, request) = text.split_once("<user_request>\n")?;
        Some(request.rsplit_once("\n</user_request>")?.0)
    });
    request
        .or_else(|| texts().next())
        .unwrap_or_default()
        .to_owned()
}
