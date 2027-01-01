//! Grok sends questions through its own ACP request. It keys the reply by
//! question text, even when it supplied ids for the controls.

use std::collections::{BTreeMap, HashSet};

use serde_json::{Value, json};

use crate::{Answers, Question, QuestionOption};

/// A Grok prompt can end via an extension before the normal JSON-RPC response.
/// The CLI also sends background completions on the same connection.
#[must_use]
pub fn grok_completion(method: &str, params: &Value, session: &str, prompt: &str) -> Option<Value> {
    if params["sessionId"] != session || params["_meta"]["isReplay"] == true {
        return None;
    }
    let notice = match method {
        "x.ai/session/prompt_complete" | "_x.ai/session/prompt_complete" => params,
        "x.ai/session_notification" | "_x.ai/session_notification" | "_x.ai/session/update"
            if params["update"]["sessionUpdate"] == "turn_completed" =>
        {
            &params["update"]
        }
        _ => return None,
    };
    let id = text(&notice["promptId"]).or_else(|| text(&notice["prompt_id"]))?;
    if id != prompt || id.starts_with("task-completed-") {
        return None;
    }
    let reason = text(&notice["stopReason"]).or_else(|| text(&notice["stop_reason"]))?;
    matches!(
        reason,
        "end_turn"
            | "cancelled"
            | "refusal"
            | "max_tokens"
            | "max_turn_requests"
            | "rate_limit"
            | "error"
    )
    .then(|| json!({"stopReason":reason,"usage":notice["usage"]}))
}

pub struct GrokQuestions {
    pub questions: Vec<Question>,
    previews: BTreeMap<String, BTreeMap<String, String>>,
}

fn text(value: &Value) -> Option<&str> {
    value.as_str().filter(|s| !s.trim().is_empty())
}

impl GrokQuestions {
    #[must_use]
    pub fn parse(params: &Value) -> Option<Self> {
        let list = params["questions"].as_array()?;
        let mut questions = Vec::new();
        let mut previews = BTreeMap::new();
        let mut ids = HashSet::new();
        let mut seen = HashSet::new();
        for (index, item) in list.iter().enumerate() {
            let question = text(&item["question"])?;
            let id = text(&item["id"]).map_or_else(|| format!("question-{index}"), str::to_owned);
            if !ids.insert(id.clone()) || !seen.insert(question) {
                return None;
            }
            let multi = item["multiSelect"] == true || item["multi_select"] == true;
            let mut options = Vec::new();
            let mut labels = HashSet::new();
            let mut contents = BTreeMap::new();
            for entry in item["options"].as_array()? {
                let label = text(&entry["label"])?;
                if !labels.insert(label) {
                    return None;
                }
                let mut description = text(&entry["description"]).unwrap_or(label).to_owned();
                if !multi && let Some(preview) = text(&entry["preview"]) {
                    description.push('\n');
                    description.push_str(preview);
                    contents.insert(label.to_owned(), preview.to_owned());
                }
                options.push(QuestionOption {
                    label: label.to_owned(),
                    description,
                    value: None,
                });
            }
            if !contents.is_empty() {
                previews.insert(id.clone(), contents);
            }
            questions.push(Question {
                id,
                question: question.to_owned(),
                header: "Question".to_owned(),
                options,
                multi_select: multi,
                allow_custom_answer: Some(true),
                required: None,
                min_selections: None,
            });
        }
        (!questions.is_empty()).then_some(Self {
            questions,
            previews,
        })
    }

    #[must_use]
    pub fn cancelled() -> Value {
        json!({"outcome":"cancelled"})
    }

    #[must_use]
    pub fn respond(&self, answers: &Answers) -> Value {
        let mut selected = json!({});
        let mut annotations = json!({});
        for question in &self.questions {
            let Some(answer) = answers.get(&question.id) else {
                continue;
            };
            let values = answer
                .as_array()
                .map_or_else(|| std::slice::from_ref(answer), Vec::as_slice);
            let mut labels = Vec::new();
            let mut notes = Vec::new();
            for value in values.iter().filter_map(text) {
                if question.options.iter().any(|option| option.label == value) {
                    if !labels.contains(&value) {
                        labels.push(value);
                    }
                } else {
                    notes.push(value);
                }
            }
            if labels.is_empty() && !notes.is_empty() {
                labels.push("Other");
            }
            if !question.multi_select && labels.len() != 1 {
                continue;
            }
            let key = question.question.as_str();
            if let Some(preview) = self
                .previews
                .get(&question.id)
                .and_then(|options| options.get(*labels.first()?))
            {
                annotations[key]["preview"] = json!(preview);
            }
            if !notes.is_empty() {
                annotations[key]["notes"] = json!(notes.join("\n"));
            }
            selected[key] = json!(labels);
        }
        if selected
            .as_object()
            .is_none_or(|answers| answers.is_empty())
        {
            return Self::cancelled();
        }
        let mut reply = json!({"outcome":"accepted","answers":selected});
        if annotations
            .as_object()
            .is_some_and(|notes| !notes.is_empty())
        {
            reply["annotations"] = annotations;
        }
        reply
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grok_background_or_replayed_completions_cannot_end_the_current_prompt() {
        let wire = "_x.ai/session/update";
        let mut params = json!({"sessionId":"ours","update":{"sessionUpdate":"turn_completed","prompt_id":"active","stop_reason":"rate_limit"}});
        assert_eq!(
            grok_completion(wire, &params, "ours", "active").unwrap()["stopReason"],
            "rate_limit"
        );
        assert!(grok_completion(wire, &params, "other", "active").is_none());
        assert!(grok_completion(wire, &params, "ours", "different").is_none());
        params["_meta"] = json!({"isReplay":true});
        assert!(grok_completion(wire, &params, "ours", "active").is_none());
        let background =
            json!({"sessionId":"ours","promptId":"task-completed-test","stopReason":"end_turn"});
        assert!(
            grok_completion(
                "x.ai/session/prompt_complete",
                &background,
                "ours",
                "active"
            )
            .is_none()
        );
    }

    #[test]
    fn grok_answers_use_original_labels_and_separate_free_text() {
        let form = GrokQuestions::parse(&json!({"questions":[
            {"id":"one","question":"Which tree?","multiSelect":null,"options":[
                {"label":"Oak","description":"An oak","preview":"oak.txt"}]},
            {"question":"Which leaves?","multiSelect":true,"options":[
                {"label":"Red"},{"label":"Green"}]},
            {"question":"Why?","options":[]}
        ]}))
        .unwrap();
        assert!(!form.questions[0].multi_select);
        assert!(form.questions[0].options[0].description.contains("oak.txt"));
        let answers = Answers::from([
            ("one".into(), json!("Oak")),
            ("question-1".into(), json!(["Green", "Red", "Dry"])),
            ("question-2".into(), json!("For a trail")),
        ]);
        assert_eq!(
            form.respond(&answers),
            json!({
                "outcome":"accepted",
                "answers":{"Which tree?":["Oak"],"Which leaves?":["Green","Red"],"Why?":["Other"]},
                "annotations":{"Which tree?":{"preview":"oak.txt"},"Which leaves?":{"notes":"Dry"},"Why?":{"notes":"For a trail"}}
            })
        );
        assert_eq!(form.respond(&Answers::new()), GrokQuestions::cancelled());
        let repeated = json!({"question":"Same?","options":[]});
        assert!(GrokQuestions::parse(&json!({"questions":[repeated,repeated]})).is_none());
    }
}
