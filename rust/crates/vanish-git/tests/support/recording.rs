//! What every step of a scenario answered and left behind, kept in `recorded/<test>.json.gz`.
//!
//! The recordings were once compared with the original. `VANISH_RENEW=1` writes them again from
//! what this crate does now, so look at each difference before you do that.

use std::collections::BTreeMap;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use serde_json::Value;

type Steps = Vec<(String, Value)>;

/// The name of a step with its input. The keys are in one order, also when another crate of the
/// build turns on `preserve_order` of serde_json.
pub fn step_name(op: &str, input: &Value) -> String {
    let mut input = input.clone();
    input.sort_all_objects();
    format!("{op} {input}")
}

pub struct Recording {
    path: PathBuf,
    scenarios: BTreeMap<String, Steps>,
    renewed: Option<Mutex<BTreeMap<String, Steps>>>,
}

impl Recording {
    pub fn open(test: &str) -> Self {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/recorded");
        let path = folder.join(format!("{test}.json.gz"));
        let scenarios = File::open(&path).map_or_else(
            |_| BTreeMap::new(),
            |file| serde_json::from_reader(GzDecoder::new(file)).unwrap(),
        );
        let renewed = std::env::var_os("VANISH_RENEW").map(|_| Mutex::default());
        Self {
            path,
            scenarios,
            renewed,
        }
    }

    /// Fails when it is dropped with a step that differs, is missing or was not taken.
    pub fn scenario(&self, name: &str) -> Scenario<'_> {
        let recorded = self
            .scenarios
            .get(&on_this_system(name))
            .or_else(|| self.scenarios.get(name));
        assert!(
            recorded.is_some() || self.renewed.is_some(),
            "{name}: not recorded in {}",
            self.path.display()
        );
        Scenario {
            recording: self,
            name: name.to_owned(),
            recorded: recorded.map(Vec::as_slice).unwrap_or_default(),
            steps: Vec::new(),
            state: String::new(),
            differences: Vec::new(),
        }
    }
}

/// A scenario that ends differently here than on Windows is recorded under this name too.
fn on_this_system(name: &str) -> String {
    format!("{name} on {}", std::env::consts::OS)
}

impl Drop for Recording {
    fn drop(&mut self) {
        let Some(renewed) = self.renewed.take() else {
            return;
        };
        let mut all = std::mem::take(&mut self.scenarios);
        for (name, steps) in renewed.into_inner().unwrap() {
            let own = on_this_system(&name);
            all.remove(&own);
            let is_shared = cfg!(windows) || all.get(&name).is_none_or(|known| *known == steps);
            all.insert(if is_shared { name } else { own }, steps);
        }
        std::fs::create_dir_all(self.path.parent().unwrap()).unwrap();
        let mut file = GzEncoder::new(File::create(&self.path).unwrap(), Compression::best());
        serde_json::to_writer(&mut file, &all).unwrap();
        file.finish().unwrap();
    }
}

pub struct Scenario<'a> {
    recording: &'a Recording,
    name: String,
    recorded: &'a [(String, Value)],
    steps: Steps,
    /// The last state, which a step that changed nothing does not repeat.
    state: String,
    differences: Vec<String>,
}

impl Scenario<'_> {
    pub fn answer(&mut self, step: &str, ours: &Value) {
        self.answer_without(step, ours, &[]);
    }

    /// As [`Self::answer`], leaving out members this crate no longer fills.
    pub fn answer_without(&mut self, step: &str, ours: &Value, gone: &[&str]) {
        let Some(recorded) = self.next(step, ours.clone()) else {
            return;
        };
        let (recorded, ours) = (without(recorded, gone), without(ours.clone(), gone));
        if recorded != ours {
            self.differ(step, &pretty(&recorded), &pretty(&ours));
        }
    }

    /// Passes over the recorded answer of something this crate no longer does.
    pub fn skip(&mut self, step: &str) {
        self.next(step, Value::Null);
    }

    /// Everything a step could have changed, as [`super::snapshot`] writes it.
    pub fn state(&mut self, step: &str, ours: String) {
        let changed = ours != self.state;
        let kept = if changed {
            Value::from(ours.as_str())
        } else {
            Value::Null
        };
        let Some(recorded) = self.next(step, kept) else {
            self.state = ours;
            return;
        };
        if let Value::String(recorded) = recorded {
            self.state = recorded;
        }
        if ours != self.state {
            let recorded = self.state.clone();
            self.differ(step, &recorded, &ours);
        }
    }

    /// The recorded value of this step, unless the recording is made now.
    fn next(&mut self, step: &str, ours: Value) -> Option<Value> {
        let at = self.steps.len();
        self.steps.push((step.to_owned(), ours));
        if self.recording.renewed.is_some() {
            return None;
        }
        let (name, value) = self.recorded.get(at).unwrap_or_else(|| {
            panic!("{}: {step} is not recorded", self.name);
        });
        assert_eq!(name, step, "{}: another step is recorded", self.name);
        Some(value.clone())
    }

    fn differ(&mut self, step: &str, recorded: &str, ours: &str) {
        let (recorded, ours): (Vec<&str>, Vec<&str>) =
            (recorded.lines().collect(), ours.lines().collect());
        let at = recorded
            .iter()
            .zip(&ours)
            .position(|(a, b)| a != b)
            .unwrap_or_else(|| recorded.len().min(ours.len()));
        let around = |lines: &[&str]| {
            lines[at.saturating_sub(3).min(lines.len())..lines.len().min(at + 5)].join("\n")
        };
        self.differences.push(format!(
            "{}: {step} (line {at})\n--- recorded\n{}\n--- now\n{}",
            self.name,
            around(&recorded),
            around(&ours)
        ));
    }
}

fn without(value: Value, gone: &[&str]) -> Value {
    match value {
        Value::Object(map) => map
            .into_iter()
            .filter(|(key, _)| !gone.contains(&key.as_str()))
            .map(|(key, value)| (key, without(value, gone)))
            .collect(),
        Value::Array(items) => items.into_iter().map(|item| without(item, gone)).collect(),
        other => other,
    }
}

fn pretty(value: &Value) -> String {
    serde_json::to_string_pretty(value).unwrap()
}

impl Drop for Scenario<'_> {
    fn drop(&mut self) {
        let differences = self.differences.join("\n");
        if std::thread::panicking() {
            eprintln!("{differences}");
            return;
        }
        if let Some(renewed) = &self.recording.renewed {
            let steps = std::mem::take(&mut self.steps);
            let known = renewed.lock().unwrap().insert(self.name.clone(), steps);
            assert!(known.is_none(), "{} is there twice", self.name);
            return;
        }
        assert!(
            self.differences.is_empty(),
            "{} differences\n{differences}",
            self.differences.len()
        );
        assert_eq!(
            self.steps.len(),
            self.recorded.len(),
            "{}: recorded steps were not taken",
            self.name
        );
    }
}
