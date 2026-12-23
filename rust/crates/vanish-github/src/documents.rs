//! The GraphQL documents of the TypeScript server, exactly as it sends them.

use std::collections::{BTreeSet, HashMap};
use std::sync::OnceLock;

use serde_json::{Map, Value};

const FILES: [&str; 8] = [
    include_str!("queries/issues.graphql"),
    include_str!("queries/pullRequestBatches.graphql"),
    include_str!("queries/pullRequestListings.graphql"),
    include_str!("queries/pullRequestMutations.graphql"),
    include_str!("queries/pullRequestReads.graphql"),
    include_str!("queries/pullRequestReviews.graphql"),
    include_str!("queries/sourceControlProvider.graphql"),
    include_str!("queries/stackActions.graphql"),
];

/// One top-level `query`, `mutation` or `fragment`, without comments.
struct Definition {
    name: String,
    text: String,
    spreads: Vec<String>,
}

fn strip_comments(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let mut in_string = false;
    let mut in_comment = false;
    let mut escaped = false;
    for c in source.chars() {
        if in_comment {
            if c != '\n' {
                continue;
            }
            in_comment = false;
        }
        if in_string {
            in_string = escaped || c != '"';
            escaped = !escaped && c == '\\';
        } else if c == '#' {
            in_comment = true;
            continue;
        } else if c == '"' {
            in_string = true;
        }
        out.push(c);
    }
    out
}

fn name_at(text: &str) -> String {
    text.chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect()
}

fn definitions(source: &str) -> Vec<Definition> {
    let source = strip_comments(source);
    let mut out = Vec::new();
    let mut depth = 0_i32;
    let mut start = 0;
    for (at, c) in source.char_indices() {
        match c {
            '{' | '(' => depth += 1,
            ')' => depth -= 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    let text = source[start..=at].trim().to_owned();
                    start = at + 1;
                    let after_keyword = text.split_once(' ').map_or("", |(_, rest)| rest);
                    let spreads = text
                        .split("...")
                        .skip(1)
                        .map(|rest| name_at(rest.trim_start()))
                        .filter(|name| !name.is_empty() && name != "on")
                        .collect();
                    out.push(Definition {
                        name: name_at(after_keyword.trim_start()),
                        text,
                        spreads,
                    });
                }
            }
            _ => {}
        }
    }
    out
}

struct Library {
    /// Each operation with the fragments it reaches.
    operations: HashMap<String, (String, String)>,
}

fn library() -> &'static Library {
    static LIBRARY: OnceLock<Library> = OnceLock::new();
    LIBRARY.get_or_init(|| {
        let mut operations = HashMap::new();
        for file in FILES {
            let definitions = definitions(file);
            let fragments: HashMap<&str, &Definition> = definitions
                .iter()
                .filter(|definition| definition.text.starts_with("fragment "))
                .map(|definition| (definition.name.as_str(), definition))
                .collect();
            for definition in &definitions {
                if definition.text.starts_with("fragment ") {
                    continue;
                }
                let mut reached = BTreeSet::new();
                let mut pending: Vec<&str> =
                    definition.spreads.iter().map(String::as_str).collect();
                while let Some(name) = pending.pop() {
                    if reached.insert(name)
                        && let Some(fragment) = fragments.get(name)
                    {
                        pending.extend(fragment.spreads.iter().map(String::as_str));
                    }
                }
                let used = reached
                    .iter()
                    .filter_map(|name| fragments.get(name))
                    .map(|fragment| fragment.text.as_str())
                    .collect::<Vec<_>>()
                    .join("\n");
                operations.insert(definition.name.clone(), (definition.text.clone(), used));
            }
        }
        Library { operations }
    })
}

/// The request document for one operation. An unknown name yields an empty document, which GitHub
/// refuses; a test checks every name the crate uses.
#[must_use]
pub fn document(operation: &str) -> String {
    library()
        .operations
        .get(operation)
        .map(|(text, fragments)| format!("{text}\n{fragments}"))
        .unwrap_or_default()
}

/// `$a: String!, $b: Int` split at top level.
fn declarations(list: &str) -> Vec<(&str, &str)> {
    list.split('$')
        .skip(1)
        .filter_map(|part| part.trim_end_matches([',', ' ', '\n']).split_once(':'))
        .map(|(name, kind)| (name.trim(), kind.trim().trim_end_matches(',').trim()))
        .collect()
}

/// The top-level selections of a body, each with its arguments, directives and block.
fn root_fields(body: &str) -> Vec<&str> {
    let mut fields = Vec::new();
    let mut depth = 0_i32;
    let mut start = 0;
    for (at, c) in body.char_indices() {
        match c {
            '{' | '(' => depth += 1,
            ')' => depth -= 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    fields.push(body[start..=at].trim());
                    start = at + 1;
                }
            }
            _ => {}
        }
    }
    let rest = body[start..].trim();
    if !rest.is_empty() {
        fields.push(rest);
    }
    fields
}

fn rename(text: &str, names: &[&str], index: usize) -> String {
    let mut out = String::with_capacity(text.len() + 32);
    let mut rest = text;
    while let Some(at) = rest.find('$') {
        out.push_str(&rest[..=at]);
        rest = &rest[at + 1..];
        if names.contains(&name_at(rest).as_str()) {
            out.push_str(&format!("_{index}_"));
        }
    }
    out.push_str(rest);
    out
}

/// One request that runs `operation` once per entry of `inputs`, its root fields under `_<i>_`
/// aliases. Fragments must not use variables, which the batched operations respect.
#[must_use]
pub fn batch(operation: &str, inputs: &[Map<String, Value>]) -> (String, Map<String, Value>) {
    let mut variables = Map::new();
    let Some((text, fragments)) = library().operations.get(operation) else {
        return (String::new(), variables);
    };
    let Some(open) = text.find('{') else {
        return (String::new(), variables);
    };
    let head = &text[..open];
    let rest = text[open + 1..].trim_end();
    // Only the operation's own brace: a compact document ends in several.
    let body = rest.strip_suffix('}').unwrap_or(rest);
    let keyword = name_at(head);
    let declared = head
        .find('(')
        .zip(head.rfind(')'))
        .map_or_else(Vec::new, |(from, to)| declarations(&head[from + 1..to]));
    let names: Vec<&str> = declared.iter().map(|(name, _)| *name).collect();
    let mut signature = Vec::new();
    let mut selections = Vec::new();
    for (index, input) in inputs.iter().enumerate() {
        for (name, kind) in &declared {
            signature.push(format!("$_{index}_{name}: {kind}"));
            if let Some(value) = input.get(*name) {
                variables.insert(format!("_{index}_{name}"), value.clone());
            }
        }
        for field in root_fields(body) {
            let name = name_at(field);
            let aliased = field[name.len()..].trim_start().starts_with(':');
            let field = rename(field, &names, index);
            selections.push(if aliased {
                format!("_{index}_{field}")
            } else {
                format!("_{index}_{name}: {field}")
            });
        }
    }
    let query = format!(
        "{keyword} {operation}({}) {{\n{}\n}}\n{fragments}",
        signature.join(", "),
        selections.join("\n")
    );
    (query, variables)
}

/// The part of a batched answer that belongs to entry `index`, under the operation's own names.
#[must_use]
pub fn unbatch(data: &Value, index: usize) -> Value {
    let prefix = format!("_{index}_");
    Value::Object(
        data.as_object()
            .into_iter()
            .flatten()
            .filter_map(|(key, value)| {
                key.strip_prefix(&prefix)
                    .map(|name| (name.to_owned(), value.clone()))
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_batch_aliases_every_root_field_and_renames_its_variables() {
        let input = |number: u32| {
            json!({ "owner": "o", "name": "n", "number": number })
                .as_object()
                .cloned()
                .unwrap_or_default()
        };
        let (query, variables) = batch("PullRequestStats", &[input(1), input(2)]);
        assert!(query.starts_with("query PullRequestStats($_0_owner: String!, $_0_name: String!, $_0_number: Int!, $_1_owner: String!"));
        assert!(query.contains("_1_repository: repository(owner:$_1_owner name:$_1_name)"));
        assert_eq!(variables["_1_number"], 2);
        assert_eq!(query.matches('{').count(), query.matches('}').count());
        let answer = json!({ "_0_repository": 1, "_1_repository": 2 });
        assert_eq!(unbatch(&answer, 1), json!({ "repository": 2 }));
    }
}
