//! The issue templates of a repository: the Markdown ones GitHub lists, and the YAML forms
//! written out as Markdown.

use saphyr::{LoadableYamlNode, Yaml};
use serde::Serialize;
use serde_json::Value;

use super::{Result, refuse};
use crate::value::*;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct IssueTemplate {
    pub key: String,
    pub name: String,
    pub about: String,
    pub title: String,
    pub body: String,
    pub labels: Vec<String>,
    pub assignees: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TemplateList {
    pub templates: Vec<IssueTemplate>,
    pub blank_issues_enabled: bool,
}

/// A string, number or boolean, as text.
fn scalar(value: &Yaml<'_>) -> Option<String> {
    value
        .as_str()
        .map(str::to_owned)
        .or_else(|| value.as_integer().map(|n| n.to_string()))
        .or_else(|| {
            value
                .as_floating_point()
                .filter(|n| n.is_finite())
                .map(|n| n.to_string())
        })
        .or_else(|| value.as_bool().map(|b| b.to_string()))
}

/// The value of `key`, with `null` read as absent.
fn get<'a, 'input>(value: &'a Yaml<'input>, key: &str) -> Option<&'a Yaml<'input>> {
    value.as_mapping_get(key).filter(|found| !found.is_null())
}

fn word(value: &Yaml<'_>, key: &str) -> Option<String> {
    get(value, key).and_then(scalar)
}

fn names(value: Option<&Yaml<'_>>) -> Vec<String> {
    let listed: Vec<String> = match value {
        Some(value) => match value.as_sequence() {
            Some(items) => items.iter().filter_map(scalar).collect(),
            None => scalar(value)
                .map(|text| text.split(',').map(str::to_owned).collect())
                .unwrap_or_default(),
        },
        None => Vec::new(),
    };
    listed
        .iter()
        .map(|name| name.trim().to_owned())
        .filter(|name| !name.is_empty())
        .collect()
}

/// One form field as Markdown; `None` when it is not a field.
fn field_markdown(field: &Yaml<'_>) -> Option<String> {
    let kind = get(field, "type")?.as_str()?;
    let none = Yaml::BadValue;
    let attributes = get(field, "attributes").unwrap_or(&none);
    let validations = get(field, "validations").unwrap_or(&none);
    let value = word(attributes, "value").filter(|v| !v.is_empty());
    if kind == "markdown" {
        return Some(value.unwrap_or_default());
    }
    let heading = word(attributes, "label")
        .or_else(|| word(field, "id"))
        .unwrap_or_else(|| kind.to_owned());
    let mut sections = vec![format!("### {heading}")];
    sections.extend(word(attributes, "description").filter(|d| !d.is_empty()));
    let required = |node: &Yaml<'_>| get(node, "required").and_then(Yaml::as_bool) == Some(true);
    if required(validations) {
        sections.push("Required.".to_owned());
    }
    if let Some(placeholder) = word(attributes, "placeholder").filter(|p| !p.is_empty()) {
        sections.push(format!(
            "Example:\n> {}",
            placeholder.trim().replace('\n', "\n> ")
        ));
    }
    if let Some(render) = word(attributes, "render").filter(|r| !r.is_empty()) {
        sections.push(format!("Format: {render}"));
    }
    if let Some(accept) = word(validations, "accept").filter(|a| !a.is_empty()) {
        sections.push(format!("Accepted files: {accept}"));
    }
    let options = get(attributes, "options")
        .and_then(Yaml::as_sequence)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let label = |option: &Yaml<'_>| {
        scalar(option)
            .or_else(|| word(option, "label"))
            .unwrap_or_default()
    };
    if kind == "checkboxes" {
        let lines: Vec<String> = options
            .iter()
            .map(|option| {
                let mark = if required(option) { " (required)" } else { "" };
                format!("- [ ] {}{mark}", label(option))
            })
            .collect();
        sections.push(lines.join("\n"));
    } else if kind == "dropdown" {
        let defaults: Vec<i64> = match get(attributes, "default") {
            Some(node) => match node.as_sequence() {
                Some(items) => items.iter().filter_map(Yaml::as_integer).collect(),
                None => node.as_integer().into_iter().collect(),
            },
            None => Vec::new(),
        };
        let multiple = get(attributes, "multiple").and_then(Yaml::as_bool) == Some(true);
        sections.push(
            if multiple {
                "Choose one or more:"
            } else {
                "Choose one:"
            }
            .to_owned(),
        );
        let lines: Vec<String> = options
            .iter()
            .enumerate()
            .map(|(index, option)| {
                let is_default = i64::try_from(index).is_ok_and(|i| defaults.contains(&i));
                let mark = if is_default { " (default)" } else { "" };
                format!("- {}{mark}", label(option))
            })
            .collect();
        sections.push(lines.join("\n"));
    }
    sections.extend(value);
    sections.retain(|section| !section.is_empty());
    Some(sections.join("\n\n"))
}

fn form(key: &str, document: &Yaml<'_>) -> Option<IssueTemplate> {
    let name = get(document, "name")?.as_str()?.trim();
    let about = get(document, "description")?.as_str()?;
    let fields = get(document, "body")?.as_sequence()?;
    let body = fields
        .iter()
        .map(field_markdown)
        .collect::<Option<Vec<_>>>()?;
    Some(IssueTemplate {
        key: key.to_owned(),
        name: Some(name).filter(|name| !name.is_empty())?.to_owned(),
        about: about.to_owned(),
        title: word(document, "title").unwrap_or_default(),
        labels: names(get(document, "labels")),
        assignees: names(get(document, "assignees")),
        body: body
            .into_iter()
            .filter(|b| !b.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n"),
    })
}

/// Reads the `IssueTemplates` answer. A form that cannot be read is left out; a configuration
/// that cannot be read fails the list.
///
/// # Errors
/// If GitHub cut a template off or the configuration is unreadable.
pub fn read_templates(repository: &Value) -> Result<TemplateList> {
    const OPERATION: &str = "listTemplates";
    let file = |path: &str| path.rsplit('/').next().unwrap_or_default().to_owned();
    let mut templates: Vec<(String, IssueTemplate)> = Vec::new();
    for template in list(repository, "issueTemplates") {
        let Some(filename) = trimmed(template, "filename") else {
            continue;
        };
        let strings = |connection: &str, key: &str| {
            nodes(template, connection)
                .filter_map(|node| trimmed(node, key))
                .collect()
        };
        templates.push((
            file(&filename),
            IssueTemplate {
                name: owned(template, "name"),
                about: owned(template, "about"),
                title: owned(template, "title"),
                body: owned(template, "body"),
                labels: strings("labels", "name"),
                assignees: strings("assignees", "login"),
                key: filename,
            },
        ));
    }
    let mut blank_issues_enabled = true;
    let directory = object(repository, "templateDirectory");
    for entry in directory.into_iter().flat_map(|d| list(d, "entries")) {
        let name = text(entry, "name");
        let lower = name.to_ascii_lowercase();
        if !lower.ends_with(".yml") && !lower.ends_with(".yaml") {
            continue;
        }
        let blob = object(entry, "object");
        let content = blob
            .filter(|blob| !flag(blob, "isTruncated"))
            .and_then(|blob| blob.get("text")?.as_str())
            .ok_or_else(|| {
                refuse(
                    OPERATION,
                    "GitHub returned incomplete issue template contents.",
                )
            })?;
        let config = lower == "config.yml" || lower == "config.yaml";
        let unreadable = || {
            refuse(
                OPERATION,
                "The repository has an unreadable issue template or configuration.",
            )
        };
        let parsed = Yaml::load_from_str(content);
        if config {
            let documents = parsed.map_err(|_| unreadable())?;
            if let Some(enabled) = documents
                .first()
                .and_then(|d| get(d, "blank_issues_enabled"))
            {
                blank_issues_enabled = enabled.as_bool().ok_or_else(unreadable)?;
            }
        } else if let Ok(documents) = parsed
            && let Some(read) = documents.first().and_then(|d| form(name, d))
        {
            match templates.iter_mut().find(|(held, _)| held == name) {
                Some(held) => held.1 = read,
                None => templates.push((name.to_owned(), read)),
            }
        }
    }
    Ok(TemplateList {
        templates: templates
            .into_iter()
            .map(|(_, template)| template)
            .collect(),
        blank_issues_enabled,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn writes_a_form_as_markdown() {
        let form = "name: Bug\ndescription: Broken\nlabels: bug, triage\nbody:\n  - type: dropdown\n    attributes:\n      label: OS\n      options: [Linux, Windows]\n      default: 1\n    validations:\n      required: true\n";
        let repository = json!({ "templateDirectory": { "entries": [
            { "name": "bug.yml", "object": { "text": form, "isTruncated": false } },
            { "name": "config.yml", "object": { "text": "blank_issues_enabled: false", "isTruncated": false } },
        ] } });
        let read = read_templates(&repository).ok();
        let template = read.as_ref().and_then(|list| list.templates.first());
        assert_eq!(
            template.map(|t| t.body.as_str()),
            Some("### OS\n\nRequired.\n\nChoose one:\n\n- Linux\n- Windows (default)")
        );
        assert_eq!(
            template.map(|t| t.labels.join("|")),
            Some("bug|triage".to_owned())
        );
        assert_eq!(read.map(|list| list.blank_issues_enabled), Some(false));
    }
}
