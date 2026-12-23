//! The `${{ }}` language: paths, literals, comparisons, `&& || !` and a few functions.

use serde_json::{Map, Value};

#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Literal(Value),
    /// A root name and what is read from it.
    Path(String, Vec<Expr>),
    Not(Box<Expr>),
    Binary(Op, Box<Expr>, Box<Expr>),
    Call(Function, Vec<Expr>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Or,
    And,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Function {
    Contains,
    StartsWith,
    EndsWith,
    Length,
    Lower,
    Json,
    ToJson,
}

const FUNCTIONS: [(&str, Function, usize); 7] = [
    ("contains", Function::Contains, 2),
    ("starts_with", Function::StartsWith, 2),
    ("ends_with", Function::EndsWith, 2),
    ("length", Function::Length, 1),
    ("lower", Function::Lower, 1),
    ("json", Function::Json, 1),
    ("to_json", Function::ToJson, 1),
];

const MAX_DEPTH: usize = 32;

struct Parser<'a> {
    rest: &'a str,
    depth: usize,
}

impl<'a> Parser<'a> {
    fn eat(&mut self, token: &str) -> bool {
        self.rest = self.rest.trim_start();
        match self.rest.strip_prefix(token) {
            Some(rest) => {
                self.rest = rest;
                true
            }
            None => false,
        }
    }

    fn expect(&mut self, token: &str) -> Result<(), String> {
        if self.eat(token) {
            Ok(())
        } else {
            Err(format!("expected `{token}`{}", self.found()))
        }
    }

    fn found(&self) -> String {
        let next: String = self.rest.trim_start().chars().take(12).collect();
        if next.is_empty() {
            " at the end".to_owned()
        } else {
            format!(" before `{next}`")
        }
    }

    fn word(&mut self) -> Option<&'a str> {
        self.rest = self.rest.trim_start();
        let end = self
            .rest
            .find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '-'))
            .unwrap_or(self.rest.len());
        if end == 0
            || self
                .rest
                .starts_with(|c: char| c.is_ascii_digit() || c == '-')
        {
            return None;
        }
        let (word, rest) = self.rest.split_at(end);
        self.rest = rest;
        Some(word)
    }

    fn or(&mut self) -> Result<Expr, String> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err("the expression is nested too deeply".to_owned());
        }
        let mut left = self.and()?;
        while self.eat("||") {
            left = Expr::Binary(Op::Or, Box::new(left), Box::new(self.and()?));
        }
        self.depth -= 1;
        Ok(left)
    }

    fn and(&mut self) -> Result<Expr, String> {
        let mut left = self.comparison()?;
        while self.eat("&&") {
            left = Expr::Binary(Op::And, Box::new(left), Box::new(self.comparison()?));
        }
        Ok(left)
    }

    fn comparison(&mut self) -> Result<Expr, String> {
        let left = self.unary()?;
        for (token, op) in [
            ("==", Op::Eq),
            ("!=", Op::Ne),
            ("<=", Op::Le),
            (">=", Op::Ge),
            ("<", Op::Lt),
            (">", Op::Gt),
        ] {
            if self.eat(token) {
                return Ok(Expr::Binary(op, Box::new(left), Box::new(self.unary()?)));
            }
        }
        Ok(left)
    }

    fn unary(&mut self) -> Result<Expr, String> {
        let mut negations = 0usize;
        while self.eat("!") {
            negations += 1;
        }
        let mut value = self.primary()?;
        for _ in 0..negations.min(MAX_DEPTH) {
            value = Expr::Not(Box::new(value));
        }
        Ok(value)
    }

    fn string(&mut self, quote: char) -> Result<Expr, String> {
        // A doubled quote stands for itself.
        let mut text = String::new();
        let mut chars = self.rest.char_indices().peekable();
        while let Some((at, c)) = chars.next() {
            if c != quote {
                text.push(c);
            } else if chars.peek().is_some_and(|(_, next)| *next == quote) {
                text.push(quote);
                chars.next();
            } else {
                self.rest = self.rest.get(at + 1..).unwrap_or_default();
                return Ok(Expr::Literal(Value::String(text)));
            }
        }
        Err("a text is not closed".to_owned())
    }

    fn primary(&mut self) -> Result<Expr, String> {
        if self.eat("(") {
            let inner = self.or()?;
            self.expect(")")?;
            return Ok(inner);
        }
        for quote in ['\'', '"'] {
            if self.eat(quote.encode_utf8(&mut [0; 4])) {
                return self.string(quote);
            }
        }
        self.rest = self.rest.trim_start();
        if self
            .rest
            .starts_with(|c: char| c.is_ascii_digit() || c == '-')
        {
            let end = self
                .rest
                .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-'))
                .unwrap_or(self.rest.len());
            let (number, rest) = self.rest.split_at(end);
            self.rest = rest;
            return serde_json::from_str(number)
                .map(Expr::Literal)
                .map_err(|_| format!("`{number}` is not a number"));
        }
        let Some(word) = self.word() else {
            return Err(format!("expected a value{}", self.found()));
        };
        match word {
            "true" => return Ok(Expr::Literal(Value::Bool(true))),
            "false" => return Ok(Expr::Literal(Value::Bool(false))),
            "null" => return Ok(Expr::Literal(Value::Null)),
            _ => {}
        }
        if self.eat("(") {
            let Some((_, function, arity)) = FUNCTIONS.iter().find(|(name, ..)| *name == word)
            else {
                return Err(format!("there is no function `{word}`"));
            };
            let mut arguments = Vec::new();
            if !self.eat(")") {
                loop {
                    arguments.push(self.or()?);
                    if !self.eat(",") {
                        break;
                    }
                }
                self.expect(")")?;
            }
            if arguments.len() != *arity {
                return Err(format!("`{word}` takes {arity} value(s)"));
            }
            return Ok(Expr::Call(*function, arguments));
        }
        let mut path = Vec::new();
        loop {
            if self.eat(".") {
                let Some(field) = self.word() else {
                    return Err(format!("expected a name after `.`{}", self.found()));
                };
                path.push(Expr::Literal(Value::String(field.to_owned())));
            } else if self.eat("[") {
                path.push(self.or()?);
                self.expect("]")?;
            } else {
                return Ok(Expr::Path(word.to_owned(), path));
            }
        }
    }
}

/// An expression written bare, or wrapped in `${{ }}`.
pub fn parse(source: &str) -> Result<Expr, String> {
    let source = source.trim();
    let wrapped = source.strip_prefix("${{");
    let mut parser = Parser {
        rest: wrapped.unwrap_or(source),
        depth: 0,
    };
    let expr = parser.or()?;
    if wrapped.is_some() {
        parser.expect("}}")?;
    }
    if parser.rest.trim().is_empty() {
        Ok(expr)
    } else {
        Err(format!("unexpected text{}", parser.found()))
    }
}

/// A string with expressions in it.
#[derive(Debug, Clone, PartialEq)]
pub enum Part {
    Text(String),
    Expr(Expr),
}

pub fn template(source: &str) -> Result<Vec<Part>, String> {
    let mut parts = Vec::new();
    let mut rest = source;
    while let Some(start) = rest.find("${{") {
        let (text, from) = rest.split_at(start);
        if !text.is_empty() {
            parts.push(Part::Text(text.to_owned()));
        }
        let mut parser = Parser {
            rest: from.get(3..).unwrap_or_default(),
            depth: 0,
        };
        parts.push(Part::Expr(parser.or()?));
        parser.expect("}}")?;
        rest = parser.rest;
    }
    if !rest.is_empty() || parts.is_empty() {
        parts.push(Part::Text(rest.to_owned()));
    }
    Ok(parts)
}

pub fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}

/// A value as part of a text: nothing for null, JSON for lists and objects.
pub fn text(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn equal(a: &Value, b: &Value) -> bool {
    match (a.as_f64(), b.as_f64()) {
        (Some(a), Some(b)) => a == b,
        _ => a == b,
    }
}

fn order(a: &Value, b: &Value) -> Option<std::cmp::Ordering> {
    match (a, b) {
        (Value::String(a), Value::String(b)) => Some(a.cmp(b)),
        _ => a.as_f64()?.partial_cmp(&b.as_f64()?),
    }
}

/// What `expr` is, reading names from `scope`. A path that leads nowhere is null.
pub fn eval(expr: &Expr, scope: &Map<String, Value>) -> Value {
    match expr {
        Expr::Literal(value) => value.clone(),
        Expr::Path(root, path) => {
            let mut at = scope.get(root).unwrap_or(&Value::Null);
            for part in path {
                let key = eval(part, scope);
                at = match (at, &key) {
                    (Value::Object(map), Value::String(key)) => map.get(key),
                    (Value::Array(items), key) => key
                        .as_u64()
                        .and_then(|index| items.get(usize::try_from(index).ok()?)),
                    _ => None,
                }
                .unwrap_or(&Value::Null);
            }
            at.clone()
        }
        Expr::Not(inner) => Value::Bool(!truthy(&eval(inner, scope))),
        Expr::Binary(op, left, right) => {
            let left = eval(left, scope);
            match op {
                Op::Or if truthy(&left) => left,
                Op::And if !truthy(&left) => left,
                Op::Or | Op::And => eval(right, scope),
                _ => {
                    let right = eval(right, scope);
                    let ordered = order(&left, &right);
                    Value::Bool(match op {
                        Op::Eq => equal(&left, &right),
                        Op::Ne => !equal(&left, &right),
                        Op::Lt => ordered.is_some_and(std::cmp::Ordering::is_lt),
                        Op::Le => ordered.is_some_and(std::cmp::Ordering::is_le),
                        Op::Gt => ordered.is_some_and(std::cmp::Ordering::is_gt),
                        _ => ordered.is_some_and(std::cmp::Ordering::is_ge),
                    })
                }
            }
        }
        Expr::Call(function, arguments) => {
            let mut values = arguments.iter().map(|a| eval(a, scope));
            let first = values.next().unwrap_or(Value::Null);
            let second = values.next().unwrap_or(Value::Null);
            match function {
                Function::Contains => Value::Bool(match &first {
                    Value::Array(items) => items.iter().any(|item| equal(item, &second)),
                    other => text(other).contains(&text(&second)),
                }),
                Function::StartsWith => Value::Bool(text(&first).starts_with(&text(&second))),
                Function::EndsWith => Value::Bool(text(&first).ends_with(&text(&second))),
                Function::Length => Value::from(match &first {
                    Value::Array(items) => items.len(),
                    Value::Object(map) => map.len(),
                    other => text(other).chars().count(),
                }),
                Function::Lower => Value::String(text(&first).to_lowercase()),
                Function::Json => serde_json::from_str(&text(&first)).unwrap_or(Value::Null),
                Function::ToJson => Value::String(first.to_string()),
            }
        }
    }
}

/// Every root name `expr` reads, with the first field read from it.
pub fn roots(expr: &Expr, found: &mut Vec<(String, Option<String>)>) {
    match expr {
        Expr::Literal(_) => {}
        Expr::Path(root, path) => {
            let first = match path.first() {
                Some(Expr::Literal(Value::String(field))) => Some(field.clone()),
                _ => None,
            };
            found.push((root.clone(), first));
            path.iter().for_each(|part| roots(part, found));
        }
        Expr::Not(inner) => roots(inner, found),
        Expr::Binary(_, left, right) => {
            roots(left, found);
            roots(right, found);
        }
        Expr::Call(_, arguments) => arguments.iter().for_each(|a| roots(a, found)),
    }
}
