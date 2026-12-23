//! Questions an agent asks through `elicitation/create` forms.
//!
//! Replaces `packages/provider-acp/src/server/elicitationForm.ts` and the `ask_question` form
//! handling of `AntigravityProtocol.ts`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value, json};

use crate::event::{Question, QuestionOption};

/// Answers by question id: a string, a list of strings, a boolean or a number.
pub type Answers = BTreeMap<String, Value>;

#[derive(Debug, Clone)]
enum Field {
    Text {
        allows_empty: bool,
    },
    Number {
        integer: bool,
    },
    Boolean,
    Choice(Vec<String>),
    MultiChoice {
        values: Vec<String>,
        min: u64,
        max: u64,
    },
}

/// A form as the user answers it.
#[derive(Debug)]
pub struct Form {
    pub questions: Vec<Question>,
    fields: Vec<(String, Field)>,
    required: HashSet<String>,
    /// Single choice id to the optional "other" text field folded into it.
    companions: HashMap<String, String>,
    ask_question: Option<AskQuestion>,
}

/// What `agy`'s `ask_question` form needs on top of the shared rules.
#[derive(Debug)]
struct AskQuestion {
    /// Multi-select questions whose "other" field was folded in, with their option values.
    multi_other: HashMap<String, HashSet<String>>,
    /// Label to wire value per question, when every question is answered by label.
    labels: Option<HashMap<String, Vec<(String, String)>>>,
}

fn text(value: Option<&Value>) -> Option<&str> {
    let value = value?.as_str()?.trim();
    (!value.is_empty()).then_some(value)
}

fn quoted(value: &str) -> String {
    Value::from(value).to_string()
}

fn option_value(option: &QuestionOption) -> &str {
    option.value.as_deref().unwrap_or(&option.label)
}

fn distinct(options: &[QuestionOption]) -> bool {
    let mut seen = HashSet::new();
    options.iter().all(|option| seen.insert(&option.label))
}

fn quote_label(option: &mut QuestionOption) {
    let label = quoted(option_value(option));
    if option.description == option.label {
        option.description.clone_from(&label);
    }
    option.label = label;
}

/// Colliding labels show their quoted values; every value is quoted if those still collide.
fn distinct_labels(options: Vec<QuestionOption>) -> Vec<QuestionOption> {
    if distinct(&options) {
        return options;
    }
    let mut counts = HashMap::<String, usize>::new();
    for option in &options {
        *counts.entry(option.label.clone()).or_default() += 1;
    }
    let mut relabeled = options.clone();
    for option in &mut relabeled {
        if counts.get(&option.label) != Some(&1) {
            quote_label(option);
        }
    }
    if distinct(&relabeled) {
        return relabeled;
    }
    let mut all = options;
    all.iter_mut().for_each(quote_label);
    all
}

fn enum_options(entries: Option<&Value>) -> Option<Vec<QuestionOption>> {
    let entries = entries?.as_array()?;
    if entries.is_empty() {
        return None;
    }
    let values: Vec<&str> = entries.iter().map(Value::as_str).collect::<Option<_>>()?;
    let mut counts = HashMap::<&str, usize>::new();
    for value in &values {
        *counts.entry(value.trim()).or_default() += 1;
    }
    let mut options: Vec<QuestionOption> = values
        .iter()
        .map(|value| {
            let plain = value.trim();
            let label = if !plain.is_empty() && counts.get(plain) == Some(&1) {
                plain.to_owned()
            } else {
                quoted(value)
            };
            QuestionOption {
                description: label.clone(),
                label,
                value: Some((*value).to_owned()),
            }
        })
        .collect();
    // A quoted fallback can collide with a literal label.
    if !distinct(&options) {
        for option in &mut options {
            option.label = quoted(option_value(option));
            option.description.clone_from(&option.label);
        }
    }
    Some(options)
}

/// `{const, title, description}` entries of `oneOf` and `anyOf`.
fn titled_options(entries: Option<&Value>) -> Option<Vec<QuestionOption>> {
    let entries = entries?.as_array()?;
    if entries.is_empty() {
        return None;
    }
    let options = entries
        .iter()
        .map(|entry| {
            let value = entry.get("const")?.as_str()?;
            let label = text(entry.get("title"))
                .or_else(|| text(entry.get("const")))
                .map_or_else(|| quoted(value), str::to_owned);
            Some(QuestionOption {
                description: text(entry.get("description"))
                    .map_or_else(|| label.clone(), str::to_owned),
                label,
                value: Some(value.to_owned()),
            })
        })
        .collect::<Option<Vec<_>>>()?;
    Some(distinct_labels(options))
}

fn values_of(options: &[QuestionOption]) -> Vec<String> {
    options
        .iter()
        .map(|option| option_value(option).to_owned())
        .collect()
}

fn parse_field(property: &Value) -> Option<(Field, Vec<QuestionOption>)> {
    let present = |key: &str| property.get(key).filter(|value| !value.is_null());
    match property.get("type")?.as_str()? {
        "string" => {
            if present("enum").is_none() && present("oneOf").is_none() {
                let allows_empty = !property
                    .get("minLength")
                    .and_then(Value::as_f64)
                    .is_some_and(|min| min > 0.0);
                return Some((Field::Text { allows_empty }, Vec::new()));
            }
            let options = match property.get("oneOf") {
                Some(one_of @ Value::Array(_)) => titled_options(Some(one_of)),
                _ => enum_options(property.get("enum")),
            }?;
            Some((Field::Choice(values_of(&options)), options))
        }
        "array" => {
            let items = property.get("items")?.as_object()?;
            let options = match items.get("type") {
                Some(Value::String(kind)) if kind == "string" => enum_options(items.get("enum")),
                None => titled_options(items.get("anyOf")),
                Some(_) => None,
            }?;
            let values = values_of(&options);
            let distinct_values = values.iter().collect::<HashSet<_>>().len() as u64;
            let min = property
                .get("minItems")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let max = property
                .get("maxItems")
                .and_then(Value::as_u64)
                .unwrap_or(u64::MAX);
            // Empty-only questions carry no choice worth asking.
            if max == 0 || min > max || min > distinct_values {
                return None;
            }
            Some((Field::MultiChoice { values, min, max }, options))
        }
        "boolean" => {
            let option = |label: &str, description: &str| QuestionOption {
                label: label.into(),
                description: description.into(),
                value: Some(label.into()),
            };
            Some((
                Field::Boolean,
                vec![option("true", "Yes"), option("false", "No")],
            ))
        }
        kind @ ("number" | "integer") => Some((
            Field::Number {
                integer: kind == "integer",
            },
            Vec::new(),
        )),
        _ => None,
    }
}

/// The exact value of a decimal literal in a form equal values share.
fn exact_decimal(literal: &str) -> Option<String> {
    static DECIMAL: LazyLock<Option<Regex>> =
        LazyLock::new(|| Regex::new(r"(?i)^([+-]?)(\d*)(?:\.(\d*))?(?:e([+-]?\d+))?$").ok());
    let converted;
    let literal = match radix_literal(literal) {
        Some(value) => {
            converted = value.to_string();
            &converted
        }
        None => literal,
    };
    let found = DECIMAL.as_ref()?.captures(literal)?;
    let group = |index| found.get(index).map_or("", |part| part.as_str());
    let digits = format!("{}{}", group(2), group(3));
    let significant = digits.trim_start_matches('0');
    if significant.is_empty() {
        return Some("0".into());
    }
    let trimmed = significant.trim_end_matches('0');
    let exponent: i64 = found.get(4).map_or(Some(0), |e| e.as_str().parse().ok())?;
    let scale = exponent - i64::try_from(group(3).len()).ok()?
        + i64::try_from(significant.len() - trimmed.len()).ok()?;
    let sign = if group(1) == "-" { "-" } else { "" };
    Some(format!("{sign}{trimmed}e{scale}"))
}

/// `0x`, `0o` and `0b` literals, which JavaScript's `Number` also reads.
fn radix_literal(literal: &str) -> Option<u128> {
    let (prefix, digits) = literal.split_at_checked(2)?;
    let radix = match prefix {
        "0x" | "0X" => 16,
        "0o" | "0O" => 8,
        "0b" | "0B" => 2,
        _ => return None,
    };
    u128::from_str_radix(digits, radix).ok()
}

/// A number as JavaScript would write it into JSON.
fn json_number(value: f64) -> Value {
    if value.fract() == 0.0 {
        let digits = format!("{value}");
        if let Ok(whole) = digits.parse::<i64>() {
            return whole.into();
        }
        if let Ok(whole) = digits.parse::<u64>() {
            return whole.into();
        }
    }
    json!(value)
}

fn typed_answer(field: &Field, answer: &Value) -> Option<Value> {
    match field {
        // The client answers a skipped optional text question with "".
        Field::Text { allows_empty } => answer
            .as_str()
            .filter(|text| !text.is_empty() || *allows_empty)
            .map(Value::from),
        Field::Boolean => match answer {
            Value::Bool(flag) => Some(Value::Bool(*flag)),
            Value::String(text) if text == "true" => Some(Value::Bool(true)),
            Value::String(text) if text == "false" => Some(Value::Bool(false)),
            _ => None,
        },
        Field::Number { integer } => {
            let literal = answer.as_str().map(str::trim);
            let parsed = match (answer, literal) {
                (Value::Number(number), _) => number.as_f64()?,
                (_, Some(literal)) if !literal.is_empty() => radix_literal(literal)
                    .map(|value| value as f64)
                    .or_else(|| literal.parse().ok())?,
                _ => return None,
            };
            if !parsed.is_finite() || (*integer && parsed.fract() != 0.0) {
                return None;
            }
            // A double rounds integers past 2^53: send one only when it reads back as typed.
            if *integer
                && let Some(literal) = literal
                && exact_decimal(literal) != exact_decimal(&format!("{parsed}"))
            {
                return None;
            }
            Some(json_number(parsed))
        }
        Field::Choice(values) => answer
            .as_str()
            .filter(|chosen| values.iter().any(|value| value == chosen))
            .map(Value::from),
        Field::MultiChoice { values, min, max } => {
            let answer = answer.as_array()?;
            let mut selected: Vec<&str> = Vec::new();
            for entry in answer.iter().filter_map(Value::as_str) {
                if values.iter().any(|value| value == entry) && !selected.contains(&entry) {
                    selected.push(entry);
                }
            }
            // `[]` is an explicit empty selection; only unknown options are not one.
            if selected.is_empty() && !answer.is_empty() {
                return None;
            }
            let count = selected.len() as u64;
            (count >= *min && count <= *max).then(|| selected.into())
        }
    }
}

fn accept(content: Map<String, Value>) -> Value {
    json!({"action": "accept", "content": content})
}

fn cancel() -> Value {
    json!({"action": "cancel"})
}

fn is_ask_question_id(id: &str) -> bool {
    id.strip_prefix('q')
        .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()))
}

/// Attachment references the client appends below a chosen label.
fn is_attachment_block(value: &str) -> bool {
    static LINE: LazyLock<Option<Regex>> = LazyLock::new(|| {
        Regex::new(
            r#"^Attached (?:file|image) "(?:\\.|[^"\\])*": "(?:\\.|[^"\\])*"(?: \(text extracted to: "(?:\\.|[^"\\])*"\))?$"#,
        )
        .ok()
    });
    !value.is_empty()
        && value
            .split('\n')
            .all(|line| LINE.as_ref().is_some_and(|regex| regex.is_match(line)))
}

impl Form {
    /// The questions of `requested_schema`, or `None` when it cannot be asked.
    #[must_use]
    pub fn parse(requested_schema: &Value, message: &str) -> Option<Self> {
        let empty = Map::new();
        let properties = requested_schema
            .get("properties")
            .and_then(Value::as_object)
            .unwrap_or(&empty);
        let required: HashSet<String> = requested_schema
            .get("required")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();
        let mut fields = Vec::new();
        let mut parsed = Vec::new();
        for (id, property) in properties {
            // Question ids must survive trimming to round-trip answers.
            if id.is_empty() || id.trim() != id || !property.is_object() {
                return None;
            }
            let (field, options) = parse_field(property)?;
            fields.push((id.clone(), field));
            parsed.push((id, property, options));
        }
        let field = |wanted: &str| {
            fields
                .iter()
                .find(|(id, _)| id == wanted)
                .map(|(_, field)| field)
        };
        // An optional `<id>__other` or `<id>_other` text field is the free-text answer to
        // optional single choice `<id>`.
        let companions: HashMap<String, String> = fields
            .iter()
            .filter(|(id, kind)| matches!(kind, Field::Choice(_)) && !required.contains(id))
            .filter_map(|(id, _)| {
                [format!("{id}__other"), format!("{id}_other")]
                    .into_iter()
                    .find(|other| {
                        matches!(field(other), Some(Field::Text { .. }))
                            && !required.contains(other)
                    })
                    .map(|other| (id.clone(), other))
            })
            .collect();
        let mut questions = Vec::new();
        for (id, property, options) in parsed {
            if companions.values().any(|folded| folded == id) {
                continue;
            }
            let kind = field(id)?;
            let custom = matches!(kind, Field::Text { .. } | Field::Number { .. })
                || companions.contains_key(id);
            let multi = matches!(kind, Field::MultiChoice { .. });
            let min = match kind {
                Field::MultiChoice { min, .. } => *min,
                _ => 0,
            };
            let required_answer = required.contains(id);
            questions.push(Question {
                id: id.clone(),
                header: text(property.get("title")).map_or_else(
                    || format!("Question {}", questions.len() + 1),
                    str::to_owned,
                ),
                question: text(property.get("description"))
                    .unwrap_or(message)
                    .to_owned(),
                options,
                multi_select: multi,
                allow_custom_answer: (!custom).then_some(false),
                // An empty selection answers "none" unless the schema demands a choice.
                required: if multi {
                    (min > 0 && required_answer).then_some(true)
                } else {
                    (!required_answer).then_some(false)
                },
                min_selections: (min > 1).then(|| u32::try_from(min).unwrap_or(u32::MAX)),
            });
        }
        Some(Self {
            questions,
            fields,
            required,
            companions,
            ask_question: None,
        })
    }

    /// Like [`Form::parse`], with the handling `agy`'s `ask_question` needs: its "Other" fields,
    /// numeric option ids, lexically ordered keys and questions held in field titles.
    #[must_use]
    pub fn parse_antigravity(requested_schema: &Value, message: &str) -> Option<Self> {
        let mut form = Self::parse(requested_schema, message)?;
        let properties = requested_schema.get("properties")?.as_object()?;
        let is_other = |id: &str| {
            properties
                .get(&format!("{id}_other"))
                .is_some_and(|field| field["type"] == "string" && field["title"] == "Other")
        };
        // The shared rules fold a single choice's `qN_other`; fold a multi-select's here.
        let multi_other: HashMap<String, HashSet<String>> = form
            .questions
            .iter()
            .filter(|question| question.multi_select && is_other(&question.id))
            .map(|question| {
                (
                    question.id.clone(),
                    values_of(&question.options).into_iter().collect(),
                )
            })
            .collect();
        form.questions.retain(|question| {
            !multi_other
                .keys()
                .any(|id| format!("{id}_other") == question.id)
        });
        let ask = !form.questions.is_empty()
            && form.questions.iter().all(|question| {
                is_ask_question_id(&question.id)
                    && !question.options.is_empty()
                    && is_other(&question.id)
            });
        if form.questions.iter().all(|q| is_ask_question_id(&q.id)) {
            form.questions
                .sort_by_key(|question| question.id[1..].parse::<u64>().unwrap_or(u64::MAX));
        }
        // Answering by label works only when every question's choices can be.
        let built: Option<Vec<_>> = if ask {
            form.questions
                .iter()
                .map(|question| labelled_choices(properties.get(&question.id)?))
                .collect()
        } else {
            None
        };
        let mut labels = built.is_some().then(HashMap::new);
        for (index, question) in form.questions.iter_mut().enumerate() {
            if multi_other.contains_key(&question.id) {
                question.allow_custom_answer = Some(true);
            }
            if let (Some(built), Some(labels)) = (&built, labels.as_mut())
                && let Some((options, label_values)) = built.get(index)
            {
                question.options.clone_from(options);
                labels.insert(question.id.clone(), label_values.clone());
            }
            let field = &properties[&question.id];
            if let Some(title) = text(field.get("title"))
                && text(field.get("description")).is_none()
            {
                question.header = format!("Question {}", index + 1);
                title.clone_into(&mut question.question);
            }
        }
        // A choice the schema leaves optional can be skipped.
        for question in &mut form.questions {
            if question.required.is_none()
                && !question.multi_select
                && !question.options.is_empty()
                && !form.required.contains(&question.id)
            {
                question.required = Some(false);
            }
        }
        form.ask_question = Some(AskQuestion {
            multi_other,
            labels,
        });
        Some(form)
    }

    /// The elicitation response the user's answers make. Unknown keys and options are dropped;
    /// a required field without a valid answer cancels the form.
    #[must_use]
    pub fn respond(&self, answers: &Answers) -> Value {
        let Some(ask) = &self.ask_question else {
            return self.content(answers).map_or_else(cancel, accept);
        };
        if self
            .questions
            .iter()
            .any(|q| self.required.contains(&q.id) && !answers.contains_key(&q.id))
        {
            return cancel();
        }
        if let Some(labels) = &ask.labels {
            return self
                .content_by_label(labels, answers)
                .map_or_else(cancel, accept);
        }
        // Typed text and references appended to a selection go to `qN_other`.
        let mut prepared = answers.clone();
        for (id, values) in &ask.multi_other {
            let known = |item: &&Value| item.as_str().is_some_and(|s| values.contains(s));
            let (selected, extra): (Vec<Value>, Vec<String>) = match answers.get(id) {
                Some(Value::String(typed)) => (Vec::new(), vec![typed.clone()]),
                Some(Value::Array(items)) => (
                    items.iter().filter(known).cloned().collect(),
                    items
                        .iter()
                        .filter(|item| !known(item))
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect(),
                ),
                _ => continue,
            };
            if extra.is_empty() {
                continue;
            }
            if selected.is_empty() {
                prepared.remove(id);
            } else {
                prepared.insert(id.clone(), selected.into());
            }
            prepared.insert(format!("{id}_other"), extra.join("\n").into());
        }
        self.content(&prepared).map_or_else(cancel, accept)
    }

    fn content(&self, answers: &Answers) -> Option<Map<String, Value>> {
        let folded: HashSet<&String> = self.companions.values().collect();
        let mut content = Map::new();
        for (id, field) in &self.fields {
            if folded.contains(id) {
                continue;
            }
            let answer = answers.get(id);
            if let Some(typed) = answer.and_then(|answer| typed_answer(field, answer)) {
                content.insert(id.clone(), typed);
            } else if let Some(other) = self.companions.get(id) {
                let companion = self.fields.iter().find(|(name, _)| name == other);
                if let Some((_, companion)) = companion
                    && let Some(typed) = answer.and_then(|answer| typed_answer(companion, answer))
                {
                    content.insert(other.clone(), typed);
                }
            } else if self.required.contains(id) {
                return None;
            }
        }
        Some(content)
    }

    fn content_by_label(
        &self,
        labels: &HashMap<String, Vec<(String, String)>>,
        answers: &Answers,
    ) -> Option<Map<String, Value>> {
        let mut content = Map::new();
        for question in &self.questions {
            let id = &question.id;
            let other = format!("{id}_other");
            let needed = self.required.contains(id);
            let (Some(answer), Some(labels)) = (answers.get(id), labels.get(id)) else {
                if needed || self.required.contains(&other) {
                    return None;
                }
                continue;
            };
            let lookup = |label: &str| {
                labels
                    .iter()
                    .find(|(known, _)| known == label)
                    .map(|(_, value)| value.as_str())
            };
            if question.multi_select {
                match answer {
                    Value::String(typed) => {
                        if !typed.is_empty() {
                            content.insert(other.clone(), typed.as_str().into());
                        }
                    }
                    Value::Array(items) => {
                        let mut selected: Vec<&str> = Vec::new();
                        let mut extra: Vec<&str> = Vec::new();
                        for item in items.iter().filter_map(Value::as_str) {
                            match lookup(item) {
                                Some(value) if !selected.contains(&value) => selected.push(value),
                                Some(_) => {}
                                None if !item.is_empty() => extra.push(item),
                                None => {}
                            }
                        }
                        if !selected.is_empty() || items.is_empty() {
                            content.insert(id.clone(), selected.into());
                        }
                        if !extra.is_empty() {
                            content.insert(other.clone(), extra.join("\n").into());
                        }
                    }
                    _ => {}
                }
                if needed && !content.contains_key(id) {
                    return None;
                }
            } else if let Some(typed) = answer.as_str() {
                // The longest label followed by attachment references wins.
                let split = labels
                    .iter()
                    .filter_map(|(label, value)| {
                        let rest = typed.strip_prefix(label.as_str())?.strip_prefix("\n\n")?;
                        is_attachment_block(rest).then_some((label.len(), value, rest))
                    })
                    .max_by_key(|(length, ..)| *length);
                if let Some(value) = lookup(typed) {
                    content.insert(id.clone(), value.into());
                } else if let Some((_, value, rest)) = split {
                    content.insert(id.clone(), value.as_str().into());
                    content.insert(other.clone(), rest.into());
                } else if !typed.is_empty() {
                    content.insert(other.clone(), typed.into());
                }
                if needed && !content.contains_key(id) && !content.contains_key(&other) {
                    return None;
                }
            } else if needed {
                return None;
            }
            if self.required.contains(&other) && !content.contains_key(&other) {
                return None;
            }
        }
        Some(content)
    }
}

type Labelled = (Vec<QuestionOption>, Vec<(String, String)>);

/// Options labelled so that a label alone names its value.
fn labelled_choices(property: &Value) -> Option<Labelled> {
    // Selection limits stay with the shared rules, which enforce them.
    if property.get("minItems").is_some() || property.get("maxItems").is_some() {
        return None;
    }
    let entries = match property.get("type")?.as_str()? {
        "string" => property.get("oneOf"),
        "array" => property.get("items")?.get("anyOf"),
        _ => None,
    }?
    .as_array()?;
    if entries.is_empty() {
        return None;
    }
    let base = entries
        .iter()
        .map(|entry| {
            let value = entry.get("const")?.as_str()?;
            let label = text(entry.get("title")).map_or_else(
                || match value.trim() {
                    "" => quoted(value),
                    trimmed => trimmed.to_owned(),
                },
                str::to_owned,
            );
            Some((label, value, text(entry.get("description"))))
        })
        .collect::<Option<Vec<_>>>()?;
    let mut counts = HashMap::<&str, usize>::new();
    for (label, ..) in &base {
        *counts.entry(label).or_default() += 1;
    }
    let mut used: HashSet<String> = base
        .iter()
        .filter(|(label, ..)| counts.get(label.as_str()) == Some(&1))
        .map(|(label, ..)| label.clone())
        .collect();
    let mut options = Vec::new();
    let mut labels = Vec::new();
    for (index, (base_label, value, description)) in base.iter().enumerate() {
        let mut label = base_label.clone();
        if counts.get(base_label.as_str()).is_some_and(|n| *n > 1) {
            let mut suffix = index + 1;
            label = format!("{base_label} ({suffix})");
            while used.contains(&label) {
                suffix += 1;
                label = format!("{base_label} ({suffix})");
            }
        }
        used.insert(label.clone());
        labels.push((label.clone(), (*value).to_owned()));
        options.push(QuestionOption {
            description: description.map_or_else(|| label.clone(), str::to_owned),
            label,
            value: None,
        });
    }
    Some((options, labels))
}
