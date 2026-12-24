//! The JSON Schema a run's result is asked under (`runOutput.ts`): which schemas are taken, and
//! what a handed in value gets wrong. A keyword that would not be checked makes the schema
//! unusable instead of being skipped in silence.

use std::cell::Cell;
use std::collections::HashSet;

use serde_json::{Map, Value};

type Object = Map<String, Value>;

/// Schemas are written by agents and can multiply their own work: past these a value is refused.
const MAX_STEPS: usize = 2_000_000;
/// A message names what was expected, and nobody reads more of it than this.
const MAX_LABELS: usize = 10_000;
const MAX_DEPTH: usize = 400;
const MAX_INTEGER: f64 = 9_007_199_254_740_991.0;

/// No equivalent today either, so a schema that uses one is refused.
const UNCHECKED: [&str; 7] = [
    "$dynamicRef",
    "contains",
    "dependentRequired",
    "dependentSchemas",
    "not",
    "unevaluatedItems",
    "unevaluatedProperties",
];

/// These check something without a `type` beside them.
const TYPE_SPECIFIC: [&str; 20] = [
    "minLength",
    "maxLength",
    "pattern",
    "minimum",
    "maximum",
    "exclusiveMinimum",
    "exclusiveMaximum",
    "multipleOf",
    "properties",
    "required",
    "additionalProperties",
    "patternProperties",
    "propertyNames",
    "minProperties",
    "maxProperties",
    "items",
    "prefixItems",
    "minItems",
    "maxItems",
    "uniqueItems",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Null,
    String,
    Number,
    Integer,
    Boolean,
    Object,
    Array,
}

impl Kind {
    fn named(name: &Value) -> Option<Self> {
        Some(match name.as_str()? {
            "null" => Self::Null,
            "string" => Self::String,
            "number" => Self::Number,
            "integer" => Self::Integer,
            "boolean" => Self::Boolean,
            "object" => Self::Object,
            "array" => Self::Array,
            _ => return None,
        })
    }

    /// A number is asked for first, and then to be an integer.
    fn takes(self, value: &Value) -> bool {
        match self {
            Self::Null => value.is_null(),
            Self::String => value.is_string(),
            Self::Number | Self::Integer => value.is_number(),
            Self::Boolean => value.is_boolean(),
            Self::Object => value.is_object(),
            Self::Array => value.is_array(),
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Null => "null",
            Self::String => "string",
            Self::Number | Self::Integer => "number",
            Self::Boolean => "boolean",
            Self::Object => "object",
            Self::Array => "array",
        }
    }
}

/// The kinds `type` allows; `None` for all of them, as for a name nobody knows.
fn kinds(schema: &Object) -> Option<Vec<Kind>> {
    match schema.get("type")? {
        Value::Array(names) => names.iter().map(Kind::named).collect(),
        name => Kind::named(name).map(|kind| vec![kind]),
    }
}

fn allows(schema: &Object, wanted: &[Kind]) -> bool {
    kinds(schema).is_none_or(|kinds| kinds.iter().any(|kind| wanted.contains(kind)))
}

/// `not: {}` is how a schema says that nothing fits.
fn is_never(schema: &Object) -> bool {
    schema
        .get("not")
        .and_then(Value::as_object)
        .is_some_and(Map::is_empty)
}

/// The values `const` and `enum` leave.
fn literals(schema: &Object) -> Option<Vec<&Value>> {
    let listed = schema.get("enum").and_then(Value::as_array);
    let mut left: Vec<&Value> = match (schema.get("const"), listed) {
        (None, None) => return None,
        (Some(only), None) => vec![only],
        (None, Some(listed)) => listed.iter().collect(),
        (Some(only), Some(listed)) => listed.iter().filter(|one| same(one, only)).collect(),
    };
    if let Some(kinds) = kinds(schema) {
        left.retain(|literal| kinds.iter().any(|kind| kind.takes(literal)));
    }
    Some(left)
}

fn members<'a>(schema: &'a Object, key: &str) -> Option<&'a Vec<Value>> {
    schema.get(key).and_then(Value::as_array)
}

/// JSON equality, where 1 and 1.0 are one number.
fn same(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Number(left), Value::Number(right)) => left.as_f64() == right.as_f64(),
        (Value::Array(left), Value::Array(right)) => {
            left.len() == right.len()
                && left
                    .iter()
                    .zip(right)
                    .all(|(left, right)| same(left, right))
        }
        (Value::Object(left), Value::Object(right)) => {
            left.len() == right.len()
                && left
                    .iter()
                    .all(|(key, value)| right.get(key).is_some_and(|other| same(value, other)))
        }
        _ => left == right,
    }
}

/// The steps of a reference into the schema's own `$defs`; every other place is refused.
fn reference_path(reference: &str) -> Option<Vec<String>> {
    let fragment = reference.strip_prefix("#/$defs/")?;
    let mut bytes = Vec::with_capacity(fragment.len());
    let mut rest = fragment.bytes();
    while let Some(byte) = rest.next() {
        if byte == b'%' {
            let digit = |byte: Option<u8>| byte.and_then(|byte| char::from(byte).to_digit(16));
            let (high, low) = (digit(rest.next())?, digit(rest.next())?);
            bytes.push(u8::try_from(high * 16 + low).ok()?);
        } else {
            bytes.push(byte);
        }
    }
    let decoded = String::from_utf8(bytes).ok()?;
    Some(
        decoded
            .split('/')
            .map(|step| step.replace("~1", "/").replace("~0", "~"))
            .collect(),
    )
}

fn reference(schema: &Object) -> Option<&str> {
    schema.get("$ref").and_then(Value::as_str)
}

fn resolve<'a>(root: &'a Value, reference: &str) -> Option<&'a Value> {
    let mut found = root.get("$defs")?;
    for step in reference_path(reference)? {
        found = match found {
            Value::Object(object) => object.get(&step)?,
            Value::Array(all) => all.get(step.parse::<usize>().ok()?)?,
            _ => return None,
        };
    }
    (found.is_object() || found.is_boolean()).then_some(found)
}

/// Whether every keyword the schema reaches is checked, and no reference leads back to itself
/// without reading a property or an element first, which no value could ever satisfy.
#[must_use]
pub fn is_usable(schema: &Value) -> bool {
    let mut walk = Walk {
        root: schema,
        checked: HashSet::new(),
        open: Vec::new(),
        inner: vec![(schema, false)],
    };
    while let Some((schema, embedded)) = walk.inner.pop() {
        walk.open.clear();
        if !walk.visit(schema, embedded) {
            return false;
        }
    }
    true
}

struct Walk<'a> {
    root: &'a Value,
    checked: HashSet<*const Value>,
    /// The schemas that look at the same value as the current one.
    open: Vec<*const Value>,
    /// Properties and elements still to look at, and whether they lie below an `$id`.
    inner: Vec<(&'a Value, bool)>,
}

impl<'a> Walk<'a> {
    fn visit(&mut self, schema: &'a Value, embedded: bool) -> bool {
        let Value::Object(object) = schema else {
            return true;
        };
        if is_never(object) {
            return true;
        }
        let place = std::ptr::from_ref(schema);
        if self.open.contains(&place) || self.open.len() > MAX_DEPTH {
            return false;
        }
        if self.checked.contains(&place) {
            return true;
        }
        self.open.push(place);
        let embedded = embedded
            || (!std::ptr::eq(schema, self.root)
                && object.get("$id").is_some_and(Value::is_string));
        let usable = Self::keywords_are_checked(object)
            && self.kinds_are_checked(object, embedded)
            && self.combined(object, embedded);
        self.open.pop();
        self.checked.insert(place);
        usable
    }

    fn keywords_are_checked(object: &Object) -> bool {
        let conditional = object.contains_key("if")
            && (object.contains_key("then") || object.contains_key("else"));
        let structured = |value: &Value| value.is_object() || value.is_array();
        !conditional
            && !UNCHECKED.iter().any(|key| object.contains_key(*key))
            && !object.get("const").is_some_and(structured)
            && !members(object, "enum").is_some_and(|all| all.iter().any(structured))
    }

    fn kinds_are_checked(&mut self, object: &'a Object, embedded: bool) -> bool {
        // An agent's pattern can take forever on a value.
        if allows(object, &[Kind::String]) && object.get("pattern").is_some_and(Value::is_string) {
            return false;
        }
        if allows(object, &[Kind::Number, Kind::Integer])
            && object.get("multipleOf").and_then(Value::as_f64) == Some(0.0)
        {
            return false;
        }
        if allows(object, &[Kind::Object]) {
            let patterns = object.get("patternProperties").and_then(Value::as_object);
            if patterns.is_some_and(|patterns| !patterns.is_empty()) {
                return false;
            }
            let properties = object.get("properties").and_then(Value::as_object);
            let below = properties
                .into_iter()
                .flat_map(Map::values)
                .chain(object.get("additionalProperties"))
                .chain(object.get("propertyNames"));
            self.inner.extend(below.map(|schema| (schema, embedded)));
        }
        if allows(object, &[Kind::Array]) {
            let below = members(object, "prefixItems")
                .into_iter()
                .flatten()
                .chain(object.get("items"));
            self.inner.extend(below.map(|schema| (schema, embedded)));
        }
        true
    }

    fn combined(&mut self, object: &'a Object, embedded: bool) -> bool {
        if let Some(reference) = reference(object) {
            // Below an `$id` a reference would start from there.
            let target = resolve(self.root, reference).filter(|_| !embedded);
            if !target.is_some_and(|target| self.visit(target, false)) {
                return false;
            }
        }
        ["allOf", "anyOf", "oneOf"]
            .iter()
            .filter_map(|key| members(object, key))
            .flatten()
            .all(|member| self.visit(member, embedded))
    }
}

/// What does not fit, one line and its place per problem; `None` when the value fits.
#[must_use]
pub fn mismatch(schema: &Value, value: &Value) -> Option<String> {
    let mut check = Check {
        root: schema,
        steps: Cell::new(0),
        told: Cell::new(0),
        depth: 0,
        at: String::new(),
    };
    let mut found = Vec::new();
    check.check(schema, value, &mut found);
    if found.is_empty() {
        return None;
    }
    let lines: Vec<String> = found.iter().map(Problem::text).collect();
    Some(lines.join("\n"))
}

struct Problem {
    at: String,
    said: Said,
}

enum Said {
    /// One of these was expected, and the value is something else altogether.
    Kinds(Vec<String>),
    Limit(String),
    MissingKey,
}

impl Problem {
    fn text(&self) -> String {
        let said = match &self.said {
            Said::Kinds(labels) if labels.is_empty() => "Expected never".to_owned(),
            Said::Kinds(labels) => {
                let mut once: Vec<&str> = Vec::new();
                for label in labels {
                    if !once.contains(&label.as_str()) {
                        once.push(label);
                    }
                }
                format!("Expected {}", once.join(" | "))
            }
            Said::Limit(what) => format!("Expected {what}"),
            Said::MissingKey => "Missing key".to_owned(),
        };
        if self.at.is_empty() {
            said
        } else {
            format!("{said}\n  at {}", self.at)
        }
    }
}

struct Check<'a> {
    root: &'a Value,
    steps: Cell<usize>,
    /// Schemas asked for the names a message gives.
    told: Cell<usize>,
    depth: usize,
    /// Where the current value is, as the message writes it.
    at: String,
}

impl<'a> Check<'a> {
    fn say(&self, said: Said) -> Problem {
        Problem {
            at: self.at.clone(),
            said,
        }
    }

    /// Counts work, and says whether there was too much of it.
    fn exhausted(&self, steps: usize) -> bool {
        self.steps.set(self.steps.get() + steps);
        self.steps.get() > MAX_STEPS
    }

    fn broken(&self, what: impl Into<String>) -> Problem {
        self.say(Said::Limit(what.into()))
    }

    fn target(&self, schema: &Object) -> Option<&'a Value> {
        resolve(self.root, reference(schema)?)
    }

    /// Whether the value is of a kind the schema is about at all.
    fn fits(&self, schema: &Value, value: &Value, depth: usize) -> bool {
        let object = match schema {
            Value::Bool(allowed) => return *allowed,
            Value::Object(object) => object,
            _ => return true,
        };
        if is_never(object) || depth > MAX_DEPTH {
            return false;
        }
        // `check` refuses the value next.
        if self.exhausted(1) {
            return true;
        }
        let kind = kinds(object).is_none_or(|kinds| kinds.iter().any(|kind| kind.takes(value)));
        let literal = literals(object).is_none_or(|all| {
            all.iter()
                .any(|one| std::mem::discriminant(*one) == std::mem::discriminant(value))
        });
        kind && literal
            && self
                .target(object)
                .is_none_or(|target| self.fits(target, value, depth + 1))
            && members(object, "allOf")
                .is_none_or(|all| all.iter().all(|one| self.fits(one, value, depth + 1)))
            && ["anyOf", "oneOf"].iter().all(|key| {
                members(object, key)
                    .is_none_or(|all| all.iter().any(|one| self.fits(one, value, depth + 1)))
            })
    }

    /// The one value each required property of an object must have.
    fn marks(schema: &Object) -> Vec<(&str, &Value)> {
        let properties = schema.get("properties").and_then(Value::as_object);
        members(schema, "required")
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter_map(|name| {
                let property = properties?.get(name)?.as_object()?;
                match literals(property)?.as_slice() {
                    [only] => Some((name, *only)),
                    _ => None,
                }
            })
            .collect()
    }

    /// The schema a member of a union stands for, past its references.
    fn behind(&self, schema: &'a Value) -> &'a Value {
        let mut schema = schema;
        for _ in 0..MAX_DEPTH {
            let target = schema
                .as_object()
                .filter(|object| is_plain_reference(object))
                .and_then(|object| self.target(object));
            match target {
                Some(target) => schema = target,
                None => break,
            }
        }
        schema
    }

    /// What a value of another kind is told to be.
    fn labels(&self, schema: &'a Value, in_union: bool, depth: usize) -> Vec<String> {
        let object = match schema {
            Value::Object(object) if !is_never(object) && depth <= MAX_DEPTH => object,
            _ => return Vec::new(),
        };
        self.told.set(self.told.get() + 1);
        if self.told.get() > MAX_LABELS {
            return Vec::new();
        }
        if let Some(target) = self.target(object) {
            if is_plain_reference(object) {
                let name = reference(object).and_then(reference_path);
                return vec![name.unwrap_or_default().join("/")];
            }
            return self.labels(target, in_union, depth + 1);
        }
        if let Some(literals) = literals(object) {
            return literals.iter().map(ToString::to_string).collect();
        }
        if let Some(kinds) = kinds(object) {
            let marks = Self::marks(object);
            if in_union && kinds == [Kind::Object] && !marks.is_empty() {
                let marks: Vec<String> = marks
                    .iter()
                    .map(|(name, value)| format!("readonly {}: {value}", quoted(name)))
                    .collect();
                return vec![format!("{{ {}, ... }}", marks.join(", "))];
            }
            return kinds.iter().map(|kind| kind.label().to_owned()).collect();
        }
        for key in ["anyOf", "oneOf"] {
            if let Some(all) = members(object, key) {
                return all
                    .iter()
                    .flat_map(|one| self.labels(one, true, depth + 1))
                    .collect();
            }
        }
        members(object, "allOf")
            .into_iter()
            .flatten()
            .map(|one| self.labels(one, in_union, depth + 1))
            .find(|labels| !labels.is_empty())
            .unwrap_or_default()
    }

    fn check(&mut self, schema: &'a Value, value: &Value, out: &mut Vec<Problem>) {
        if self.exhausted(1) || self.depth > MAX_DEPTH {
            out.push(self.broken("a value that is simpler to check"));
            return;
        }
        self.depth += 1;
        self.check_here(schema, value, out);
        self.depth -= 1;
    }

    fn check_here(&mut self, schema: &'a Value, value: &Value, out: &mut Vec<Problem>) {
        let object = match schema {
            Value::Bool(false) => {
                out.push(self.say(Said::Kinds(Vec::new())));
                return;
            }
            Value::Object(object) => object,
            _ => return,
        };
        let literal =
            literals(object).is_none_or(|all| all.iter().any(|literal| same(literal, value)));
        if !literal || !self.fits(schema, value, 0) {
            out.push(self.say(Said::Kinds(self.labels(schema, false, 0))));
            return;
        }
        let before = out.len();
        match value {
            Value::Object(fields) => self.fields(object, fields, out),
            Value::Array(items) => self.items(object, items, out),
            _ => {}
        }
        if let Some(target) = self.target(object) {
            let from = out.len();
            self.check(target, value, out);
            if is_plain_reference(object) {
                let labels = self.labels(schema, false, 0);
                for problem in &mut out[from..] {
                    if problem.at == self.at && matches!(problem.said, Said::Kinds(_)) {
                        problem.said = Said::Kinds(labels.clone());
                    }
                }
            }
        }
        for member in members(object, "allOf").into_iter().flatten() {
            self.check(member, value, out);
        }
        // A value that is wrong inside is not measured as well.
        if out.len() == before {
            self.limits(object, value, out);
        }
        if out.len() == before {
            for (key, exactly_one) in [("anyOf", false), ("oneOf", true)] {
                if let Some(all) = members(object, key) {
                    self.union(all, exactly_one, value, out);
                }
            }
        }
    }

    fn below(&mut self, step: &str, schema: &'a Value, value: &Value, out: &mut Vec<Problem>) {
        let length = self.at.len();
        self.at.push_str(step);
        self.check(schema, value, out);
        self.at.truncate(length);
    }

    fn say_below(&self, step: &str, said: Said) -> Problem {
        Problem {
            at: format!("{}{step}", self.at),
            said,
        }
    }

    fn excess(&self, step: &str) -> Problem {
        self.say_below(step, Said::Limit("no excess property".to_owned()))
    }

    fn fields(&mut self, schema: &'a Object, fields: &Object, out: &mut Vec<Problem>) {
        let properties = schema.get("properties").and_then(Value::as_object);
        let known = |name: &str| properties.is_some_and(|all| all.contains_key(name));
        let others = schema.get("additionalProperties");
        if others == Some(&Value::Bool(false)) {
            for name in fields.keys().filter(|name| !known(name)) {
                out.push(if properties.is_none_or(Map::is_empty) {
                    self.say_below(&step(name), Said::Kinds(Vec::new()))
                } else {
                    self.excess(&step(name))
                });
            }
        }
        let required: Vec<&str> = members(schema, "required")
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        for (name, property) in properties.into_iter().flatten() {
            match fields.get(name) {
                Some(field) => self.below(&step(name), property, field, out),
                None if required.contains(&name.as_str()) => {
                    out.push(self.say_below(&step(name), Said::MissingKey));
                }
                None => {}
            }
        }
        for name in required {
            if !known(name) && !fields.contains_key(name) {
                out.push(self.say_below(&step(name), Said::MissingKey));
            }
        }
        if let Some(others @ Value::Object(_)) = others {
            for (name, field) in fields.iter().filter(|(name, _)| !known(name)) {
                self.below(&step(name), others, field, out);
            }
        }
    }

    fn items(&mut self, schema: &'a Object, items: &[Value], out: &mut Vec<Problem>) {
        let first = members(schema, "prefixItems").map_or(&[][..], Vec::as_slice);
        let rest = schema.get("items");
        let closed = rest == Some(&Value::Bool(false))
            || (rest.is_none()
                && !first.is_empty()
                && number(schema, "maxItems") == Some(first.len() as f64));
        if closed {
            for index in first.len()..items.len() {
                out.push(self.excess(&format!("[{index}]")));
            }
        }
        let least = number(schema, "minItems").unwrap_or(0.0);
        for (index, member) in first.iter().enumerate() {
            let step = format!("[{index}]");
            match items.get(index) {
                Some(item) => self.below(&step, member, item, out),
                None if (index as f64) < least => {
                    out.push(self.say_below(&step, Said::MissingKey));
                }
                None => {}
            }
        }
        if let Some(rest @ Value::Object(_)) = rest {
            for (index, item) in items.iter().enumerate().skip(first.len()) {
                self.below(&format!("[{index}]"), rest, item, out);
            }
        }
    }

    fn limits(&mut self, schema: &'a Object, value: &Value, out: &mut Vec<Problem>) {
        // Past the whole numbers of a float a program would read another one.
        if let Value::Number(number) = value
            && kinds(schema).is_some_and(|kinds| {
                kinds.contains(&Kind::Integer) && !kinds.contains(&Kind::Number)
            })
            && !number
                .as_f64()
                .is_some_and(|number| number.fract() == 0.0 && number.abs() <= MAX_INTEGER)
        {
            out.push(self.broken("an integer"));
        }
        let mut hold = |key: &str, holds: &dyn Fn(f64) -> bool, what: &dyn Fn(f64) -> String| {
            if let Some(limit) = number(schema, key)
                && !holds(limit)
            {
                out.push(Problem {
                    at: self.at.clone(),
                    said: Said::Limit(what(limit)),
                });
            }
        };
        match value {
            Value::String(text) => {
                let length = text.chars().count() as f64;
                hold("minLength", &|least| length >= least, &|least| {
                    if least == 1.0 {
                        "a value with a length of at least 1".to_owned()
                    } else {
                        format!("a string with at least {least} code points")
                    }
                });
                hold("maxLength", &|most| length <= most, &|most| {
                    format!("a string with at most {most} code points")
                });
            }
            Value::Number(number) => {
                let number = number.as_f64().unwrap_or(f64::NAN);
                hold("minimum", &|least| number >= least, &|least| {
                    format!("a value greater than or equal to {least}")
                });
                hold("maximum", &|most| number <= most, &|most| {
                    format!("a value less than or equal to {most}")
                });
                hold("exclusiveMinimum", &|least| number > least, &|least| {
                    format!("a value greater than {least}")
                });
                hold("exclusiveMaximum", &|most| number < most, &|most| {
                    format!("a value less than {most}")
                });
                hold("multipleOf", &|unit| is_multiple(number, unit), &|unit| {
                    format!("a value that is a multiple of {unit}")
                });
            }
            Value::Array(items) => {
                let length = items.len() as f64;
                hold("minItems", &|least| length >= least, &|least| {
                    format!("a value with a length of at least {least}")
                });
                hold("maxItems", &|most| length <= most, &|most| {
                    format!("a value with a length of at most {most}")
                });
                if schema.get("uniqueItems") == Some(&Value::Bool(true)) && self.repeats(items) {
                    out.push(self.broken("an array with unique items"));
                }
            }
            Value::Object(fields) => {
                let entries = |count: f64| if count == 1.0 { "entry" } else { "entries" };
                let length = fields.len() as f64;
                hold("minProperties", &|least| length >= least, &|least| {
                    format!("a value with at least {least} {}", entries(least))
                });
                hold("maxProperties", &|most| length <= most, &|most| {
                    format!("a value with at most {most} {}", entries(most))
                });
                if let Some(names) = schema.get("propertyNames") {
                    for name in fields.keys() {
                        self.below(&step(name), names, &Value::String(name.clone()), out);
                    }
                }
            }
            Value::Null | Value::Bool(_) => {}
        }
    }

    fn repeats(&mut self, items: &[Value]) -> bool {
        for (index, item) in items.iter().enumerate() {
            if self.exhausted(index) || items[..index].iter().any(|other| same(other, item)) {
                return true;
            }
        }
        false
    }

    fn union(
        &mut self,
        members: &'a [Value],
        exactly_one: bool,
        value: &Value,
        out: &mut Vec<Problem>,
    ) {
        let marked = |schema: &'a Value| match (self.behind(schema), value) {
            (Value::Object(object), Value::Object(fields)) => Self::marks(object)
                .iter()
                .all(|(name, only)| fields.get(*name).is_some_and(|field| same(field, only))),
            _ => true,
        };
        let candidates: Vec<&'a Value> = members
            .iter()
            .filter(|member| self.fits(member, value, 0) && marked(member))
            .collect();
        if candidates.is_empty() {
            let labels = members
                .iter()
                .flat_map(|member| self.labels(member, true, 0))
                .collect();
            out.push(self.say(Said::Kinds(labels)));
            return;
        }
        let mut passed = 0;
        let mut expected: Vec<String> = Vec::new();
        let mut broken: Vec<Problem> = Vec::new();
        for member in candidates {
            let mut own = Vec::new();
            self.check(member, value, &mut own);
            if own.is_empty() {
                passed += 1;
                if !exactly_one {
                    return;
                }
            }
            for problem in own {
                match problem.said {
                    Said::Kinds(labels) if problem.at == self.at => expected.extend(labels),
                    _ => broken.push(problem),
                }
            }
        }
        match passed {
            0 => {
                if !expected.is_empty() || broken.is_empty() {
                    out.push(self.say(Said::Kinds(expected)));
                }
                out.append(&mut broken);
            }
            1 => {}
            _ => out.push(self.broken("exactly one member to match")),
        }
    }
}

/// A reference with nothing beside it that checks something is told by its name.
fn is_plain_reference(schema: &Object) -> bool {
    schema.contains_key("$ref")
        && kinds(schema).is_none()
        && !["const", "enum", "allOf", "anyOf", "oneOf"]
            .iter()
            .chain(&TYPE_SPECIFIC)
            .any(|key| schema.contains_key(*key))
}

fn number(schema: &Object, key: &str) -> Option<f64> {
    schema.get(key).and_then(Value::as_f64)
}

fn is_multiple(value: f64, unit: f64) -> bool {
    let times = value / unit;
    // 0.3 is three times 0.1 although floating point says otherwise.
    (times - times.round()).abs() <= f64::EPSILON * times.abs().max(1.0) * 4.0
}

fn quoted(name: &str) -> String {
    Value::from(name).to_string()
}

fn step(name: &str) -> String {
    format!("[{}]", quoted(name))
}
