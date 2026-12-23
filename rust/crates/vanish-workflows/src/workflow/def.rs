//! A workflow file, read into steps and checked: every mistake is reported where it is written.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use serde_json::{Map, Value};

use crate::expr::{self, Expr, Part};
use crate::schedule::{When, parse_time_of_day};
use crate::schema;
use crate::time::parse_duration;
use crate::yaml::{self, Node, Pos, Problem, Value as Yaml};

/// A value with expressions in its strings.
#[derive(Debug, Clone)]
pub enum Tpl {
    Value(Value),
    Text(Vec<Part>),
    List(Vec<Tpl>),
    Map(Vec<(String, Tpl)>),
}

impl Tpl {
    /// A string that is one expression keeps that expression's type.
    pub fn eval(&self, scope: &Map<String, Value>) -> Value {
        match self {
            Self::Value(value) => value.clone(),
            Self::Text(parts) => match parts.as_slice() {
                [Part::Expr(one)] => expr::eval(one, scope),
                parts => Value::String(
                    parts
                        .iter()
                        .map(|part| match part {
                            Part::Text(text) => text.clone(),
                            Part::Expr(one) => expr::text(&expr::eval(one, scope)),
                        })
                        .collect(),
                ),
            },
            Self::List(all) => Value::Array(all.iter().map(|t| t.eval(scope)).collect()),
            Self::Map(all) => Value::Object(
                all.iter()
                    .map(|(k, t)| (k.clone(), t.eval(scope)))
                    .collect(),
            ),
        }
    }

    /// The value as text; `None` if it is empty.
    pub fn text(&self, scope: &Map<String, Value>) -> Option<String> {
        Some(expr::text(&self.eval(scope))).filter(|t| !t.is_empty())
    }
}

#[derive(Debug, Clone)]
pub enum Trigger {
    /// `every` or `daily`.
    Schedule {
        id: String,
        when: When,
    },
    Webhook {
        name: String,
        key: Option<Tpl>,
    },
}

#[derive(Debug, Clone)]
pub enum CommandLine {
    /// One line for a shell, written as it is.
    Shell(String),
    /// A program and its arguments.
    Argv(Vec<Tpl>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shell {
    Cmd,
    Sh,
    PowerShell,
    Pwsh,
}

#[derive(Debug, Clone)]
pub struct Command {
    pub line: CommandLine,
    pub shell: Option<Shell>,
    pub env: Vec<(String, Tpl)>,
    pub cwd: Option<Tpl>,
    pub project: Option<Tpl>,
    pub timeout: Duration,
    pub retry_times: u32,
    pub retry_delay: Duration,
    pub exponential: bool,
    pub json: bool,
}

#[derive(Debug, Clone)]
pub struct Agent {
    pub brief: Tpl,
    pub title: Option<Tpl>,
    pub thread: Option<Tpl>,
    pub project: Option<Tpl>,
    pub environment: Option<Tpl>,
    pub model: Option<Tpl>,
    pub workspace: Option<Tpl>,
    pub runtime_mode: Option<Tpl>,
    pub interaction_mode: Option<Tpl>,
    pub returns: Option<Value>,
    pub timeout: Option<Duration>,
    pub quiet: Option<Duration>,
}

#[derive(Debug, Clone)]
pub struct Choice {
    pub value: String,
    pub description: Option<Tpl>,
    pub require_reason: bool,
}

#[derive(Debug, Clone)]
pub struct Ask {
    pub title: Tpl,
    pub choices: Vec<Choice>,
    pub kind: Option<String>,
    pub data: Option<Tpl>,
    pub links: Option<Tpl>,
    pub timeout: Option<Duration>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Until {
    Checks,
    Merged,
    Closed,
}

/// Which run a signal, cancel or withdrawal is for.
#[derive(Debug, Clone)]
pub enum Target {
    Run {
        run: Tpl,
        wait: Tpl,
    },
    Workflow {
        workflow: String,
        channel: Tpl,
        all: bool,
    },
}

#[derive(Debug, Clone)]
pub struct Pool {
    pub name: Tpl,
    pub limit: u32,
}

#[derive(Debug, Clone)]
pub enum Kind {
    Run(Box<Command>),
    Agent(Box<Agent>),
    Ask(Box<Ask>),
    Wait {
        channel: Option<Tpl>,
        returns: Option<Value>,
        timeout: Option<Duration>,
    },
    WaitPullRequest {
        pull_request: Tpl,
        project: Option<Tpl>,
        until: Until,
        timeout: Option<Duration>,
    },
    Sleep(Tpl),
    Parallel(Vec<Step>),
    Group(Vec<Step>),
    Each {
        items: Tpl,
        item: String,
        max_parallel: usize,
        steps: Vec<Step>,
    },
    Repeat {
        max: u32,
        until: Option<Expr>,
        steps: Vec<Step>,
    },
    Invoke {
        workflow: String,
        input: Tpl,
        key: Option<Tpl>,
        wait: bool,
    },
    Signal {
        target: Target,
        value: Tpl,
    },
    Cancel {
        run: Tpl,
        reason: Option<Tpl>,
    },
    Withdraw {
        run: Tpl,
        name: Tpl,
        reason: Tpl,
    },
    Set {
        title: Option<Tpl>,
        tags: Option<Tpl>,
        subject: Option<Tpl>,
    },
    Stop(Tpl),
    Skip(Tpl),
}

#[derive(Debug, Clone)]
pub struct Step {
    /// The id, or a name made from the step's place for one that needs none.
    pub id: String,
    pub condition: Option<Expr>,
    pub pool: Option<Pool>,
    pub allow_failure: bool,
    pub kind: Kind,
}

#[derive(Debug)]
pub struct Definition {
    pub name: String,
    pub version: u32,
    pub title: Option<Tpl>,
    pub tags: Vec<String>,
    pub input: Option<Value>,
    pub triggers: Vec<Trigger>,
    pub concurrency: Option<u32>,
    pub resume_after: Vec<Duration>,
    pub asks: Vec<(String, String)>,
    pub result: Option<Tpl>,
    pub on_end: Option<Step>,
    pub steps: Vec<Step>,
}

pub const DEFAULT_RESUME_AFTER: [Duration; 3] = [
    Duration::from_secs(5 * 60),
    Duration::from_secs(20 * 60),
    Duration::from_secs(80 * 60),
];
const COMMAND_TIMEOUT: Duration = Duration::from_secs(3600);
const STEP_KEYS: [&str; 17] = [
    "run",
    "agent",
    "ask",
    "wait",
    "wait_pull_request",
    "sleep",
    "parallel",
    "steps",
    "each",
    "repeat",
    "invoke",
    "start",
    "signal",
    "cancel",
    "withdraw",
    "set",
    "stop",
];

type Result<T> = std::result::Result<T, Problem>;

/// The keys of one map, each taken once; what is left over is a mistake.
struct Fields<'a> {
    pos: Pos,
    what: &'static str,
    entries: Vec<(&'a yaml::Key, &'a Node)>,
    known: Vec<&'static str>,
}

impl<'a> Fields<'a> {
    fn new(node: &'a Node, what: &'static str) -> Result<Self> {
        let Yaml::Map(entries) = &node.value else {
            return Err(Problem::new(node.pos, format!("{what} is a map.")));
        };
        Ok(Self {
            pos: node.pos,
            what,
            entries: entries.iter().map(|(k, v)| (k, v)).collect(),
            known: Vec::new(),
        })
    }

    fn take(&mut self, name: &'static str) -> Option<&'a Node> {
        self.known.push(name);
        let index = self.entries.iter().position(|(key, _)| key.name == name)?;
        Some(self.entries.remove(index).1)
    }

    fn require(&mut self, name: &'static str) -> Result<&'a Node> {
        self.take(name)
            .ok_or_else(|| Problem::new(self.pos, format!("{} needs `{name}`.", self.what)))
    }

    fn has(&self, name: &str) -> bool {
        self.entries.iter().any(|(key, _)| key.name == name)
    }

    fn finish(self) -> Result<()> {
        match self.entries.first() {
            None => Ok(()),
            Some((key, _)) => {
                let known: Vec<String> = self.known.iter().map(|k| format!("`{k}`")).collect();
                Err(Problem::new(
                    key.pos,
                    format!(
                        "{} does not take `{}`. It takes {}.",
                        self.what,
                        key.name,
                        known.join(", ")
                    ),
                ))
            }
        }
    }
}

fn string(node: &Node) -> Result<&str> {
    match &node.value {
        Yaml::String(s) if !s.trim().is_empty() => Ok(s),
        _ => Err(Problem::new(node.pos, "Expected text.")),
    }
}

fn boolean(node: &Node) -> Result<bool> {
    match node.value {
        Yaml::Bool(b) => Ok(b),
        _ => Err(Problem::new(node.pos, "Expected true or false.")),
    }
}

fn count(node: &Node, least: u32) -> Result<u32> {
    match node.value {
        Yaml::Int(n) => u32::try_from(n).ok().filter(|n| *n >= least),
        _ => None,
    }
    .ok_or_else(|| Problem::new(node.pos, format!("Expected a whole number from {least}.")))
}

fn list(node: &Node) -> Result<&[Node]> {
    match &node.value {
        Yaml::Seq(items) => Ok(items),
        _ => Err(Problem::new(node.pos, "Expected a list.")),
    }
}

fn duration(node: &Node) -> Result<Duration> {
    string(node)
        .ok()
        .and_then(parse_duration)
        .filter(|d| !d.is_zero())
        .ok_or_else(|| {
            Problem::new(
                node.pos,
                "Expected a duration such as `30s`, `5m`, `2h` or `1d`.",
            )
        })
}

fn json(node: &Node) -> Value {
    match &node.value {
        Yaml::Null => Value::Null,
        Yaml::Bool(b) => Value::Bool(*b),
        Yaml::Int(i) => Value::from(*i),
        Yaml::Float(f) => Value::from(*f),
        Yaml::String(s) => Value::String(s.clone()),
        Yaml::Seq(items) => Value::Array(items.iter().map(json).collect()),
        Yaml::Map(entries) => Value::Object(
            entries
                .iter()
                .map(|(k, v)| (k.name.clone(), json(v)))
                .collect(),
        ),
    }
}

fn schema_of(node: &Node) -> Result<Value> {
    let value = json(node);
    schema::check(&value).map_err(|message| Problem::new(node.pos, message))?;
    Ok(value)
}

fn is_name(text: &str) -> bool {
    text.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn name(node: &Node) -> Result<String> {
    let text = string(node)?;
    if is_name(text) {
        Ok(text.to_owned())
    } else {
        Err(Problem::new(
            node.pos,
            "A name starts with a letter and has letters, digits, `-` and `_`.",
        ))
    }
}

/// What expressions may read where they are written.
#[derive(Clone)]
struct Scope {
    names: Vec<String>,
    steps: HashSet<String>,
}

impl Scope {
    fn check(&self, expr: &Expr, pos: Pos) -> Result<()> {
        let mut roots = Vec::new();
        expr::roots(expr, &mut roots);
        for (root, field) in roots {
            if root == "steps" {
                if let Some(id) = field
                    && !self.steps.contains(&id)
                {
                    return Err(Problem::new(
                        pos,
                        format!("There is no step `{id}` before this one."),
                    ));
                }
            } else if !self.names.contains(&root) {
                return Err(Problem::new(
                    pos,
                    format!(
                        "There is no `{root}` here. Expressions read {} and `steps`.",
                        self.names
                            .iter()
                            .map(|n| format!("`{n}`"))
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                ));
            }
        }
        Ok(())
    }

    fn text(&self, node: &Node, source: &str) -> Result<Tpl> {
        let parts = expr::template(source).map_err(|m| Problem::new(node.pos, m))?;
        for part in &parts {
            if let Part::Expr(expr) = part {
                self.check(expr, node.pos)?;
            }
        }
        Ok(match parts.as_slice() {
            [Part::Text(text)] => Tpl::Value(Value::String(text.clone())),
            _ => Tpl::Text(parts),
        })
    }

    fn tpl(&self, node: &Node) -> Result<Tpl> {
        Ok(match &node.value {
            Yaml::String(s) => self.text(node, s)?,
            Yaml::Seq(items) => {
                Tpl::List(items.iter().map(|n| self.tpl(n)).collect::<Result<_>>()?)
            }
            Yaml::Map(entries) => Tpl::Map(
                entries
                    .iter()
                    .map(|(k, v)| Ok((k.name.clone(), self.tpl(v)?)))
                    .collect::<Result<_>>()?,
            ),
            _ => Tpl::Value(json(node)),
        })
    }

    fn optional(&self, node: Option<&Node>) -> Result<Option<Tpl>> {
        node.map(|n| self.tpl(n)).transpose()
    }

    /// An expression written bare or in `${{ }}`.
    fn expr(&self, node: &Node) -> Result<Expr> {
        let source = match &node.value {
            Yaml::String(s) => s.clone(),
            Yaml::Bool(b) => b.to_string(),
            _ => return Err(Problem::new(node.pos, "Expected an expression.")),
        };
        let expr = expr::parse(&source).map_err(|m| Problem::new(node.pos, m))?;
        self.check(&expr, node.pos)?;
        Ok(expr)
    }
}

/// The ids a list of steps adds, for the steps after it.
fn visible(steps: &[Step], into: &mut HashSet<String>) {
    for step in steps {
        match &step.kind {
            Kind::Parallel(inner) | Kind::Group(inner) => visible(inner, into),
            _ => {
                into.insert(step.id.clone());
            }
        }
    }
}

struct Reader {
    /// Every id of the list being read, so a repeated one is caught across parallel branches.
    taken: Vec<HashMap<String, Pos>>,
}

impl Reader {
    fn steps(&mut self, node: &Node, scope: &Scope, place: &str) -> Result<Vec<Step>> {
        let items = list(node)?;
        if items.is_empty() {
            return Err(Problem::new(node.pos, "A list of steps cannot be empty."));
        }
        let mut scope = scope.clone();
        let mut steps = Vec::with_capacity(items.len());
        for (index, item) in items.iter().enumerate() {
            let step = self.step(item, &scope, &format!("{place}{index}"))?;
            visible(std::slice::from_ref(&step), &mut scope.steps);
            steps.push(step);
        }
        Ok(steps)
    }

    /// A list of steps with names of its own: the body of `each` and `repeat`.
    fn body(&mut self, node: &Node, scope: &Scope, place: &str) -> Result<Vec<Step>> {
        self.taken.push(HashMap::new());
        let steps = self.steps(node, scope, place);
        self.taken.pop();
        steps
    }

    fn id(&mut self, node: &Node) -> Result<String> {
        let id = name(node)?;
        if let Some(taken) = self.taken.last_mut()
            && let Some(first) = taken.insert(id.clone(), node.pos)
        {
            return Err(Problem::new(
                node.pos,
                format!("The id `{id}` is already used on line {}.", first.line),
            ));
        }
        Ok(id)
    }

    fn step(&mut self, node: &Node, scope: &Scope, place: &str) -> Result<Step> {
        let mut f = Fields::new(node, "A step")?;
        let kinds: Vec<&str> = STEP_KEYS
            .iter()
            .chain(["skip"].iter())
            // `each` and `repeat` carry their body in `steps`.
            .filter(|k| f.has(k) && !(**k == "steps" && (f.has("each") || f.has("repeat"))))
            .copied()
            .collect();
        let kind = match kinds.as_slice() {
            [one] => *one,
            [] => {
                return Err(Problem::new(
                    node.pos,
                    format!(
                        "A step needs one of {}, `skip`.",
                        STEP_KEYS.map(|k| format!("`{k}`")).join(", ")
                    ),
                ));
            }
            [first, second, ..] => {
                return Err(Problem::new(
                    node.pos,
                    format!("A step does one thing, not both `{first}` and `{second}`."),
                ));
            }
        };
        let needs_id = !matches!(kind, "parallel" | "steps" | "set" | "stop" | "skip");
        let id = match f.take("id") {
            Some(node) => self.id(node)?,
            None if needs_id => {
                return Err(Problem::new(
                    node.pos,
                    format!("A `{kind}` step needs an `id`."),
                ));
            }
            None => format!("@{kind}{place}"),
        };
        let condition = f.take("if").map(|n| scope.expr(n)).transpose()?;
        let pool = f.take("pool").map(|n| self.pool(n, scope)).transpose()?;
        let allow_failure = match kind {
            "run" | "agent" => f.take("allow_failure").map(boolean).transpose()?,
            _ => None,
        }
        .unwrap_or(false);
        let kind = self.kind(kind, &mut f, scope, place)?;
        f.finish()?;
        Ok(Step {
            id,
            condition,
            pool,
            allow_failure,
            kind,
        })
    }

    fn pool(&mut self, node: &Node, scope: &Scope) -> Result<Pool> {
        let mut f = Fields::new(node, "A pool")?;
        let name = scope.tpl(f.require("name")?)?;
        let limit = count(f.require("limit")?, 1)?;
        f.finish()?;
        Ok(Pool { name, limit })
    }

    fn kind(&mut self, kind: &str, f: &mut Fields<'_>, scope: &Scope, place: &str) -> Result<Kind> {
        Ok(match kind {
            "run" => Kind::Run(Box::new(command(f, scope)?)),
            "agent" => Kind::Agent(Box::new(agent(f, scope)?)),
            "ask" => Kind::Ask(Box::new(ask(f, scope)?)),
            "wait" => {
                let wait = f.require("wait")?;
                let channel = match &wait.value {
                    Yaml::Null => None,
                    _ => {
                        let mut inner = Fields::new(wait, "`wait`")?;
                        let channel = scope.optional(inner.take("channel"))?;
                        inner.finish()?;
                        channel
                    }
                };
                Kind::Wait {
                    channel,
                    returns: f.take("returns").map(schema_of).transpose()?,
                    timeout: f.take("timeout").map(duration).transpose()?,
                }
            }
            "wait_pull_request" => {
                let pull_request = scope.tpl(f.require("wait_pull_request")?)?;
                let until = f.require("until")?;
                let until = match string(until)? {
                    "checks" => Until::Checks,
                    "merged" => Until::Merged,
                    "closed" => Until::Closed,
                    _ => {
                        return Err(Problem::new(
                            until.pos,
                            "`until` is `checks`, `merged` or `closed`.",
                        ));
                    }
                };
                Kind::WaitPullRequest {
                    pull_request,
                    until,
                    project: scope.optional(f.take("project"))?,
                    timeout: f.take("timeout").map(duration).transpose()?,
                }
            }
            "sleep" => {
                let node = f.require("sleep")?;
                let tpl = scope.tpl(node)?;
                if matches!(tpl, Tpl::Value(_)) {
                    duration(node)?;
                }
                Kind::Sleep(tpl)
            }
            "parallel" => {
                let node = f.require("parallel")?;
                let items = list(node)?;
                if items.is_empty() {
                    return Err(Problem::new(
                        node.pos,
                        "`parallel` needs at least one step.",
                    ));
                }
                // Branches do not see each other.
                let branches = items
                    .iter()
                    .enumerate()
                    .map(|(i, item)| self.step(item, scope, &format!("{place}.{i}")))
                    .collect::<Result<_>>()?;
                Kind::Parallel(branches)
            }
            "steps" => Kind::Group(self.steps(f.require("steps")?, scope, &format!("{place}."))?),
            "each" => {
                let items = scope.tpl(f.require("each")?)?;
                let item = match f.take("as") {
                    Some(node) => name(node)?,
                    None => "item".to_owned(),
                };
                let max_parallel = f
                    .take("max_parallel")
                    .map(|n| count(n, 1))
                    .transpose()?
                    .unwrap_or(1) as usize;
                let mut inner = scope.clone();
                inner.names.extend([item.clone(), "index".to_owned()]);
                Kind::Each {
                    items,
                    item,
                    max_parallel,
                    steps: self.body(f.require("steps")?, &inner, &format!("{place}."))?,
                }
            }
            "repeat" => {
                let max = count(f.require("repeat")?, 1)?;
                let mut inner = scope.clone();
                inner.names.push("attempt".to_owned());
                let steps = self.body(f.require("steps")?, &inner, &format!("{place}."))?;
                visible(&steps, &mut inner.steps);
                let until = f.take("until").map(|n| inner.expr(n)).transpose()?;
                Kind::Repeat { max, until, steps }
            }
            "invoke" | "start" => {
                let wait = kind == "invoke";
                let workflow = name(f.require(if wait { "invoke" } else { "start" })?)?;
                let input = scope
                    .optional(f.take("input"))?
                    .unwrap_or_else(|| Tpl::Value(Value::Object(Map::new())));
                Kind::Invoke {
                    workflow,
                    input,
                    key: scope.optional(f.take("key"))?,
                    wait,
                }
            }
            "signal" => {
                let node = f.require("signal")?;
                let mut t = Fields::new(node, "`signal`")?;
                let target = if t.has("run") {
                    Target::Run {
                        run: scope.tpl(t.require("run")?)?,
                        wait: scope.tpl(t.require("wait")?)?,
                    }
                } else {
                    Target::Workflow {
                        workflow: name(t.require("workflow")?)?,
                        channel: scope.tpl(t.require("channel")?)?,
                        all: t.take("all").map(boolean).transpose()?.unwrap_or(false),
                    }
                };
                t.finish()?;
                Kind::Signal {
                    target,
                    value: scope
                        .optional(f.take("value"))?
                        .unwrap_or(Tpl::Value(Value::Null)),
                }
            }
            "cancel" => Kind::Cancel {
                run: scope.tpl(f.require("cancel")?)?,
                reason: scope.optional(f.take("reason"))?,
            },
            "withdraw" => {
                let node = f.require("withdraw")?;
                let mut t = Fields::new(node, "`withdraw`")?;
                let run = scope.tpl(t.require("run")?)?;
                let question = scope.tpl(t.require("name")?)?;
                t.finish()?;
                Kind::Withdraw {
                    run,
                    name: question,
                    reason: scope.tpl(f.require("reason")?)?,
                }
            }
            "set" => {
                let node = f.require("set")?;
                let mut t = Fields::new(node, "`set`")?;
                let set = Kind::Set {
                    title: scope.optional(t.take("title"))?,
                    tags: scope.optional(t.take("tags"))?,
                    subject: scope.optional(t.take("subject"))?,
                };
                t.finish()?;
                set
            }
            "stop" => Kind::Stop(scope.tpl(f.require("stop")?)?),
            _ => Kind::Skip(scope.tpl(f.require("skip")?)?),
        })
    }
}

fn command(f: &mut Fields<'_>, scope: &Scope) -> Result<Command> {
    let run = f.require("run")?;
    let line = match &run.value {
        Yaml::String(line) => {
            if line.contains("${{") {
                return Err(Problem::new(
                    run.pos,
                    "A shell line takes no `${{ }}`, so that no value is read as code. Put the value \
                     in `env` and use the variable, or write the command as a list.",
                ));
            }
            CommandLine::Shell(line.clone())
        }
        Yaml::Seq(items) if !items.is_empty() => {
            CommandLine::Argv(items.iter().map(|n| scope.tpl(n)).collect::<Result<_>>()?)
        }
        _ => return Err(Problem::new(run.pos, "`run` is a shell line or a list.")),
    };
    let shell = match f.take("shell") {
        None => None,
        Some(node) => Some(match string(node)? {
            "cmd" => Shell::Cmd,
            "sh" => Shell::Sh,
            "powershell" => Shell::PowerShell,
            "pwsh" => Shell::Pwsh,
            _ => {
                return Err(Problem::new(
                    node.pos,
                    "`shell` is `cmd`, `sh`, `powershell` or `pwsh`.",
                ));
            }
        }),
    };
    let mut env = Vec::new();
    if let Some(node) = f.take("env") {
        let Yaml::Map(entries) = &node.value else {
            return Err(Problem::new(node.pos, "`env` is a map."));
        };
        for (key, value) in entries {
            env.push((key.name.clone(), scope.tpl(value)?));
        }
    }
    let (mut retry_times, mut retry_delay, mut exponential) = (0, Duration::from_secs(1), false);
    if let Some(node) = f.take("retry") {
        let mut r = Fields::new(node, "`retry`")?;
        retry_times = count(r.require("times")?, 0)?;
        if let Some(node) = r.take("delay") {
            retry_delay = duration(node)?;
        }
        if let Some(node) = r.take("backoff") {
            exponential = match string(node)? {
                "exponential" => true,
                "constant" => false,
                _ => {
                    return Err(Problem::new(
                        node.pos,
                        "`backoff` is `constant` or `exponential`.",
                    ));
                }
            };
        }
        r.finish()?;
    }
    let json = match f.take("output") {
        None => false,
        Some(node) => match string(node)? {
            "json" => true,
            "text" => false,
            _ => return Err(Problem::new(node.pos, "`output` is `text` or `json`.")),
        },
    };
    Ok(Command {
        line,
        shell,
        env,
        cwd: scope.optional(f.take("cwd"))?,
        project: scope.optional(f.take("project"))?,
        timeout: f
            .take("timeout")
            .map(duration)
            .transpose()?
            .unwrap_or(COMMAND_TIMEOUT),
        retry_times,
        retry_delay,
        exponential,
        json,
    })
}

fn agent(f: &mut Fields<'_>, scope: &Scope) -> Result<Agent> {
    let brief = scope.tpl(f.require("agent")?)?;
    let thread_node = f.take("thread");
    let thread = scope.optional(thread_node)?;
    if let Some(node) = thread_node
        && let Some(extra) = [
            "project",
            "environment",
            "model",
            "title",
            "workspace",
            "runtime_mode",
            "interaction_mode",
        ]
        .into_iter()
        .find(|key| f.has(key))
    {
        return Err(Problem::new(
            node.pos,
            format!("A step that continues a thread does not take `{extra}`."),
        ));
    }
    Ok(Agent {
        brief,
        thread,
        title: scope.optional(f.take("title"))?,
        project: scope.optional(f.take("project"))?,
        environment: scope.optional(f.take("environment"))?,
        model: scope.optional(f.take("model"))?,
        workspace: scope.optional(f.take("workspace"))?,
        runtime_mode: scope.optional(f.take("runtime_mode"))?,
        interaction_mode: scope.optional(f.take("interaction_mode"))?,
        returns: f
            .take("returns")
            .map(|node| {
                let mut returns = schema_of(node)?;
                schema::close(&mut returns);
                Ok(returns)
            })
            .transpose()?,
        timeout: f.take("timeout").map(duration).transpose()?,
        quiet: f.take("quiet").map(duration).transpose()?,
    })
}

fn ask(f: &mut Fields<'_>, scope: &Scope) -> Result<Ask> {
    let title = scope.tpl(f.require("ask")?)?;
    let node = f.require("choices")?;
    let mut choices: Vec<Choice> = Vec::new();
    for item in list(node)? {
        // `yes` and `no` are text here, whatever YAML versions before 1.2 thought.
        let choice = match &item.value {
            Yaml::String(value) => Choice {
                value: value.clone(),
                description: None,
                require_reason: false,
            },
            _ => {
                let mut c = Fields::new(item, "A choice")?;
                let choice = Choice {
                    value: string(c.require("value")?)?.to_owned(),
                    description: scope.optional(c.take("description"))?,
                    require_reason: c.take("require_reason").map(boolean).transpose()?
                        == Some(true),
                };
                c.finish()?;
                choice
            }
        };
        if choices.iter().any(|c| c.value == choice.value) {
            return Err(Problem::new(item.pos, "Each choice is listed once."));
        }
        choices.push(choice);
    }
    if choices.is_empty() {
        return Err(Problem::new(
            node.pos,
            "A question needs at least one choice.",
        ));
    }
    Ok(Ask {
        title,
        choices,
        kind: f.take("kind").map(name).transpose()?,
        data: scope.optional(f.take("data"))?,
        links: scope.optional(f.take("links"))?,
        timeout: f.take("timeout").map(duration).transpose()?,
    })
}

fn weekday(node: &Node) -> Result<u64> {
    let day = match &node.value {
        Yaml::Int(n) => u64::try_from(*n).ok().filter(|n| *n <= 6),
        Yaml::String(s) => ["sun", "mon", "tue", "wed", "thu", "fri", "sat"]
            .iter()
            .position(|d| s.to_ascii_lowercase().starts_with(d))
            .map(|i| i as u64),
        _ => None,
    };
    day.ok_or_else(|| Problem::new(node.pos, "A weekday is `sun` to `sat`, or 0 to 6."))
}

fn trigger(key: &str, node: &Node, workflow: &str) -> Result<Trigger> {
    Ok(match key {
        "every" => {
            let every = duration(node)?;
            if every < Duration::from_secs(60) {
                return Err(Problem::new(
                    node.pos,
                    "The shortest interval is one minute.",
                ));
            }
            let every_ms = u64::try_from(every.as_millis()).unwrap_or(u64::MAX);
            Trigger::Schedule {
                id: format!("every:{every_ms}"),
                when: When::Interval { every_ms },
            }
        }
        "daily" => {
            let (at, weekdays) = match &node.value {
                Yaml::String(_) => (node, None),
                _ => {
                    let mut f = Fields::new(node, "`daily`")?;
                    let at = f.require("at")?;
                    let weekdays = f.take("weekdays");
                    f.finish()?;
                    (at, weekdays)
                }
            };
            let time_of_day = string(at)?.to_owned();
            let (hour, minute) = parse_time_of_day(&time_of_day).ok_or_else(|| {
                Problem::new(at.pos, "Expected a 24-hour time such as \"09:00\".")
            })?;
            let mut days = match weekdays {
                Some(node) => list(node)?
                    .iter()
                    .map(weekday)
                    .collect::<Result<Vec<_>>>()?,
                None => Vec::new(),
            };
            days.sort_unstable();
            days.dedup();
            let text = if days.is_empty() || days.len() == 7 {
                "all".to_owned()
            } else {
                days.iter()
                    .map(u64::to_string)
                    .collect::<Vec<_>>()
                    .join(",")
            };
            Trigger::Schedule {
                id: format!("daily:{hour:02}:{minute:02}:{text}"),
                when: When::FixedTime {
                    time_of_day,
                    weekdays: days,
                },
            }
        }
        "webhook" => {
            let mut f = Fields::new(node, "`webhook`")?;
            let hook = name(f.require("name")?)?;
            let scope = Scope {
                names: vec!["input".to_owned()],
                steps: HashSet::new(),
            };
            let key = scope.optional(f.take("key"))?;
            f.finish()?;
            Trigger::Webhook { name: hook, key }
        }
        _ => {
            return Err(Problem::new(
                node.pos,
                format!(
                    "`{key}` is not a trigger of `{workflow}`. Triggers are `every`, `daily` and `webhook`."
                ),
            ));
        }
    })
}

fn triggers(node: &Node, workflow: &str) -> Result<Vec<Trigger>> {
    let maps: Vec<&Node> = match &node.value {
        Yaml::Seq(items) => items.iter().collect(),
        _ => vec![node],
    };
    let mut found: Vec<Trigger> = Vec::new();
    for map in maps {
        let Yaml::Map(entries) = &map.value else {
            return Err(Problem::new(
                map.pos,
                "`on` is a map of triggers, or a list of them.",
            ));
        };
        for (key, value) in entries {
            let new = trigger(&key.name, value, workflow)?;
            let twice = found.iter().any(|old| match (old, &new) {
                (Trigger::Schedule { id: a, .. }, Trigger::Schedule { id: b, .. }) => a == b,
                (Trigger::Webhook { name: a, .. }, Trigger::Webhook { name: b, .. }) => a == b,
                _ => false,
            });
            if twice {
                return Err(Problem::new(key.pos, "The same trigger is listed twice."));
            }
            found.push(new);
        }
    }
    Ok(found)
}

/// Reads one file. `stem` is the file's name without its ending.
pub fn parse(source: &str, stem: &str) -> Result<Definition> {
    let root = yaml::parse(source)?;
    let mut f = Fields::new(&root, "A workflow")?;
    let workflow = match f.take("name") {
        Some(node) => name(node)?,
        None => stem.to_owned(),
    };
    let version = f
        .take("version")
        .map(|n| count(n, 1))
        .transpose()?
        .unwrap_or(1);
    let scope = Scope {
        names: vec!["input".to_owned(), "run".to_owned()],
        steps: HashSet::new(),
    };
    let title = scope.optional(f.take("title"))?;
    let mut tags = Vec::new();
    if let Some(node) = f.take("tags") {
        for tag in list(node)? {
            tags.push(string(tag)?.to_owned());
        }
    }
    let input = f.take("input").map(schema_of).transpose()?;
    let triggers = match f.take("on") {
        Some(node) => triggers(node, &workflow)?,
        None => Vec::new(),
    };
    let concurrency = f.take("concurrency").map(|n| count(n, 1)).transpose()?;
    let resume_after = match f.take("resume_after") {
        Some(node) => list(node)?.iter().map(duration).collect::<Result<_>>()?,
        None => DEFAULT_RESUME_AFTER.to_vec(),
    };
    let mut asks = Vec::new();
    if let Some(node) = f.take("asks") {
        let Yaml::Map(entries) = &node.value else {
            return Err(Problem::new(
                node.pos,
                "`asks` is a map of kinds to labels.",
            ));
        };
        for (key, label) in entries {
            asks.push((key.name.clone(), string(label)?.to_owned()));
        }
    }
    let mut reader = Reader {
        taken: vec![HashMap::new()],
    };
    let steps_node = f.require("steps")?;
    let steps = reader.steps(steps_node, &scope, "")?;
    let mut after = scope.clone();
    visible(&steps, &mut after.steps);
    let result = after.optional(f.take("result"))?;
    let on_end = match f.take("on_end") {
        None => None,
        Some(node) => {
            let mut ending = after.clone();
            ending.names.push("end".to_owned());
            let mut e = Fields::new(node, "`on_end`")?;
            let command = command(&mut e, &ending)?;
            e.finish()?;
            Some(Step {
                id: "@end".to_owned(),
                condition: None,
                pool: None,
                allow_failure: false,
                kind: Kind::Run(Box::new(command)),
            })
        }
    };
    f.finish()?;
    let definition = Definition {
        name: workflow,
        version,
        title,
        tags,
        input,
        triggers,
        concurrency,
        resume_after,
        asks,
        result,
        on_end,
        steps,
    };
    check_kinds(&definition.steps, &definition.asks, steps_node.pos)?;
    Ok(definition)
}

/// A question's kind has to be one the workflow lists.
fn check_kinds(steps: &[Step], asks: &[(String, String)], pos: Pos) -> Result<()> {
    for step in steps {
        match &step.kind {
            Kind::Ask(ask) => {
                if let Some(kind) = &ask.kind
                    && !asks.iter().any(|(k, _)| k == kind)
                {
                    return Err(Problem::new(
                        pos,
                        format!(
                            "Step `{}`: `asks` does not list the kind `{kind}`.",
                            step.id
                        ),
                    ));
                }
            }
            Kind::Parallel(inner)
            | Kind::Group(inner)
            | Kind::Each { steps: inner, .. }
            | Kind::Repeat { steps: inner, .. } => check_kinds(inner, asks, pos)?,
            _ => {}
        }
    }
    Ok(())
}
