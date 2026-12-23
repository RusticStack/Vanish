//! Types whose wire form differs from their shape.

use serde::de::Error as _;
use serde::ser::{Error as _, SerializeStruct};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

use crate::check::{self, Checked, Rule};
use crate::de::{self, Tagged};
use crate::*;

/// A file sent with a message.
#[derive(Debug, Clone, PartialEq)]
pub struct ChatFileAttachment {
    pub id: String,
    pub name: String,
    pub mime_type: String,
    /// The real size, which may be past what older peers accept.
    pub size_bytes: u64,
    pub source: Option<PastedTextAttachmentSource>,
}

/// The largest `sizeBytes` written; a bigger file carries its size in `fullSizeBytes`.
const MAX_WRITTEN_FILE_BYTES: u64 = 50 * 1024 * 1024;
const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChatFileAttachmentWire {
    r#type: lit::File,
    id: String,
    name: String,
    mime_type: String,
    size_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source: Option<PastedTextAttachmentSource>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    full_size_bytes: Option<u64>,
}

const FILE_SIZE_RULES: &[Rule] = &[
    Rule::SafeInt,
    Rule::Ge(1.0),
    Rule::Le(MAX_FILE_BYTES as f64),
];

impl ChatFileAttachment {
    fn validate(&mut self) -> Checked {
        check::text(
            &mut self.id,
            &[
                Rule::Trim,
                Rule::NonBlank,
                Rule::Max(128),
                Rule::Pattern("(?i)^[a-z0-9_-]+$"),
            ],
        )?;
        check::text(
            &mut self.name,
            &[Rule::Trim, Rule::NonBlank, Rule::Max(255)],
        )?;
        check::text(
            &mut self.mime_type,
            &[Rule::Trim, Rule::NonBlank, Rule::Max(100)],
        )?;
        check::int(self.size_bytes, FILE_SIZE_RULES)
    }
}

impl<'de> Deserialize<'de> for ChatFileAttachment {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let wire = ChatFileAttachmentWire::deserialize(deserializer)?;
        check::int(wire.size_bytes, FILE_SIZE_RULES).map_err(D::Error::custom)?;
        let mut file = Self {
            id: wire.id,
            name: wire.name,
            mime_type: wire.mime_type,
            size_bytes: wire.full_size_bytes.unwrap_or(wire.size_bytes),
            source: wire.source,
        };
        file.validate().map_err(D::Error::custom)?;
        Ok(file)
    }
}

impl Serialize for ChatFileAttachment {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        ChatFileAttachmentWire {
            r#type: lit::File,
            id: self.id.clone(),
            name: self.name.clone(),
            mime_type: self.mime_type.clone(),
            size_bytes: self.size_bytes.min(MAX_WRITTEN_FILE_BYTES),
            source: self.source.clone(),
            full_size_bytes: (self.size_bytes > MAX_WRITTEN_FILE_BYTES).then_some(self.size_bytes),
        }
        .serialize(serializer)
    }
}

/// The options chosen for a model.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct ProviderOptionSelections(pub Vec<ProviderOptionSelection>);

impl Serialize for ProviderOptionSelections {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for ProviderOptionSelections {
    /// Reads the list, or the object of `id: value` that agents still send.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        match Value::deserialize(deserializer)? {
            Value::Object(object) => Ok(Self(
                object
                    .into_iter()
                    .filter_map(|(id, value)| {
                        let id = check::js_trim(&id);
                        let value = match value {
                            Value::String(text) => {
                                let text = check::js_trim(&text);
                                (!text.is_empty())
                                    .then(|| ProviderOptionSelectionValue::Text(text.to_owned()))
                            }
                            Value::Bool(flag) => Some(ProviderOptionSelectionValue::Flag(flag)),
                            _ => None,
                        }?;
                        (!id.is_empty()).then(|| ProviderOptionSelection {
                            id: id.to_owned(),
                            value,
                        })
                    })
                    .collect(),
            )),
            value => Vec::deserialize(value).map(Self).map_err(D::Error::custom),
        }
    }
}

/// The target options of an MCP tool call, as a list or an object of `id: value`.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct OrchestratorMcpTargetOptions(pub Vec<ProviderOptionSelection>);

impl Serialize for OrchestratorMcpTargetOptions {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for OrchestratorMcpTargetOptions {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = match Value::deserialize(deserializer)? {
            Value::Object(object) => object
                .into_iter()
                .map(|(id, value)| serde_json::json!({ "id": id, "value": value }))
                .collect(),
            value => value,
        };
        Vec::deserialize(value).map(Self).map_err(D::Error::custom)
    }
}

/// Which provider instance runs which model.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelSelection {
    pub instance_id: ProviderInstanceId,
    pub model: String,
    pub options: Option<ProviderOptionSelections>,
}

impl<'de> Deserialize<'de> for ModelSelection {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Wire {
            instance_id: Option<String>,
            /// The name `instanceId` had before provider instances.
            provider: Option<String>,
            model: String,
            options: Option<ProviderOptionSelections>,
        }

        let wire = Wire::deserialize(deserializer)?;
        let instance_id = wire
            .instance_id
            .or(wire.provider)
            .ok_or_else(|| D::Error::missing_field("instanceId"))?;
        let mut model = wire.model;
        check::text(&mut model, &[Rule::Trim, Rule::NonBlank]).map_err(D::Error::custom)?;
        Ok(Self {
            instance_id: ProviderInstanceId::new(instance_id).map_err(D::Error::custom)?,
            model,
            options: wire.options,
        })
    }
}

impl Serialize for ModelSelection {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut state = serializer.serialize_struct("ModelSelection", 3)?;
        state.serialize_field("instanceId", &self.instance_id)?;
        state.serialize_field("model", &self.model)?;
        match &self.options {
            Some(options) => state.serialize_field("options", options)?,
            None => state.skip_field("options")?,
        }
        state.end()
    }
}

/// The value of a provider environment variable: the text, or where to read it.
#[derive(Debug, Clone, PartialEq)]
pub enum EnvironmentValue {
    Text(String),
    Secret(SecretReference),
}

/// One variable of a provider instance.
#[derive(Debug, Clone, PartialEq)]
pub struct ProviderInstanceEnvironmentVariable {
    pub name: String,
    pub value: EnvironmentValue,
    pub sensitive: bool,
    pub value_redacted: Option<bool>,
}

impl<'de> Deserialize<'de> for ProviderInstanceEnvironmentVariable {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Wire {
            name: String,
            value: Option<String>,
            sensitive: Option<bool>,
            #[serde(default, deserialize_with = "de::some")]
            value_redacted: Option<bool>,
            #[serde(default, deserialize_with = "de::some")]
            secret: Option<SecretReference>,
        }

        let wire = Wire::deserialize(deserializer)?;
        let mut name = wire.name;
        check::text(
            &mut name,
            &[
                Rule::Trim,
                Rule::NonBlank,
                Rule::Max(128),
                Rule::Pattern("^[a-zA-Z_][a-zA-Z0-9_]*$"),
            ],
        )
        .map_err(D::Error::custom)?;
        let sensitive = wire.secret.is_some() || wire.sensitive.unwrap_or(false);
        Ok(Self {
            name,
            value: match wire.secret {
                Some(secret) => EnvironmentValue::Secret(secret),
                None => EnvironmentValue::Text(wire.value.unwrap_or_default()),
            },
            sensitive,
            value_redacted: wire.value_redacted,
        })
    }
}

impl Serialize for ProviderInstanceEnvironmentVariable {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut state = serializer.serialize_struct("ProviderInstanceEnvironmentVariable", 5)?;
        state.serialize_field("name", &self.name)?;
        // A reference sits beside an empty value.
        let (value, secret) = match &self.value {
            EnvironmentValue::Text(text) => (text.as_str(), None),
            EnvironmentValue::Secret(secret) => ("", Some(secret)),
        };
        state.serialize_field("value", value)?;
        state.serialize_field("sensitive", &self.sensitive)?;
        match &self.value_redacted {
            Some(redacted) => state.serialize_field("valueRedacted", redacted)?,
            None => state.skip_field("valueRedacted")?,
        }
        match secret {
            Some(secret) => state.serialize_field("secret", secret)?,
            None => state.skip_field("secret")?,
        }
        state.end()
    }
}

/// Host kinds travel in separate lists; decoded they are all in `hosts`.
const HOST_LISTS: [(&str, &[&str]); 3] = [
    ("hosts", &["local", "ssh"]),
    ("easHosts", &["eas"]),
    ("simlockHosts", &["simlock"]),
];

fn host_kind(host: &Value) -> &str {
    host.get("kind").and_then(Value::as_str).unwrap_or_default()
}

impl<'de> Deserialize<'de> for DeviceServiceState {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let mut value = Value::deserialize(deserializer)?;
        let Value::Object(object) = &mut value else {
            return Err(D::Error::custom("expected an object"));
        };
        let mut hosts = Vec::new();
        for (field, kinds) in HOST_LISTS {
            match object.shift_remove(field) {
                Some(Value::Array(list)) => {
                    if list.iter().any(|host| !kinds.contains(&host_kind(host))) {
                        return Err(D::Error::custom(format_args!(
                            "unexpected host kind in {field}"
                        )));
                    }
                    hosts.extend(list);
                }
                None | Some(Value::Null) if field != "hosts" => {}
                _ => return Err(D::Error::custom(format_args!("expected a list in {field}"))),
            }
        }
        object.insert("hosts".to_owned(), Value::Array(hosts));
        DeviceServiceState::deserialize(value).map_err(D::Error::custom)
    }
}

impl Serialize for DeviceServiceState {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut value = DeviceServiceState::serialize(self, serde_json::value::Serializer)
            .map_err(S::Error::custom)?;
        if let Value::Object(object) = &mut value {
            let hosts = match object.shift_remove("hosts") {
                Some(Value::Array(hosts)) => hosts,
                _ => Vec::new(),
            };
            let mut lists: [Vec<Value>; 3] = Default::default();
            for host in hosts {
                let kind = host_kind(&host);
                let list = HOST_LISTS
                    .iter()
                    .position(|(_, kinds)| kinds.contains(&kind));
                lists[list.unwrap_or_default()].push(host);
            }
            for ((field, _), list) in HOST_LISTS.into_iter().zip(lists) {
                object.insert(field.to_owned(), Value::Array(list));
            }
        }
        value.serialize(serializer)
    }
}

/// An icon from another server; `None` for a kind this build does not draw.
#[derive(Debug, Clone, PartialEq)]
pub struct ReceivedProjectIcon(pub Option<ProjectIconOverride>);

impl Serialize for ReceivedProjectIcon {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for ReceivedProjectIcon {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        if de::has_unknown_tag::<ProjectIconOverride>(&value) {
            return Ok(Self(None));
        }
        ProjectIconOverride::deserialize(value)
            .map(|icon| Self(Some(icon)))
            .map_err(D::Error::custom)
    }
}

/// Stored tags. A damaged value reads as no tags.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct StoredThreadTags(pub Vec<String>);

impl Serialize for StoredThreadTags {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for StoredThreadTags {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        Ok(Self(Vec::deserialize(value).unwrap_or_default()))
    }
}

/// The accounts of a usage source hub. No kept source has one, so the list is empty.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct NoHubAccounts;

impl Serialize for NoHubAccounts {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        [(); 0].serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for NoHubAccounts {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Vec::<serde::de::IgnoredAny>::deserialize(deserializer).map(|_| Self)
    }
}

/// What woke an agent.
#[derive(Debug, Clone, PartialEq)]
pub enum OrchestrationV2NotificationSource {
    DelegatedTask(DelegatedTaskNotificationSource),
    /// Written as `background_task` with `work: "subagent"`.
    Subagent(SubagentNotificationSource),
    /// Written as `background_command`.
    Command(CommandNotificationSource),
    Monitor(Box<MonitorNotificationSource>),
    /// Also what an unknown kind reads as.
    BackgroundTask,
    System(SystemNotificationSource),
}

impl<'de> Deserialize<'de> for OrchestrationV2NotificationSource {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let mut value = Value::deserialize(deserializer)?;
        let kind = de::tag::<D::Error>(&value, "kind")?.map(str::to_owned);
        let decoded = match kind.as_deref() {
            Some("delegated_task") => {
                DelegatedTaskNotificationSource::deserialize(value).map(Self::DelegatedTask)
            }
            Some("background_task")
                if value.get("work").and_then(Value::as_str) == Some("subagent") =>
            {
                value["kind"] = "subagent".into();
                // A subagent source that does not decode is still a background task.
                Ok(SubagentNotificationSource::deserialize(value)
                    .map_or(Self::BackgroundTask, Self::Subagent))
            }
            Some("subagent") => SubagentNotificationSource::deserialize(value).map(Self::Subagent),
            Some("command" | "background_command") => {
                value["kind"] = "command".into();
                CommandNotificationSource::deserialize(value).map(Self::Command)
            }
            Some("monitor") => MonitorNotificationSource::deserialize(value)
                .map(|source| Self::Monitor(Box::new(source))),
            Some("system") => SystemNotificationSource::deserialize(value).map(Self::System),
            _ => Ok(Self::BackgroundTask),
        };
        decoded.map_err(D::Error::custom)
    }
}

impl Serialize for OrchestrationV2NotificationSource {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let rewritten =
            |source: Result<Value, serde_json::Error>, kind: &str, work: Option<&str>| {
                let mut value = source.map_err(S::Error::custom)?;
                value["kind"] = kind.into();
                if let Some(work) = work {
                    value["work"] = work.into();
                }
                Ok(value)
            };
        match self {
            Self::DelegatedTask(source) => source.serialize(serializer),
            Self::Subagent(source) => rewritten(
                serde_json::to_value(source),
                "background_task",
                Some("subagent"),
            )?
            .serialize(serializer),
            Self::Command(source) => {
                rewritten(serde_json::to_value(source), "background_command", None)?
                    .serialize(serializer)
            }
            Self::Monitor(source) => source.serialize(serializer),
            Self::BackgroundTask => {
                let mut state = serializer.serialize_struct("BackgroundTask", 1)?;
                state.serialize_field("kind", "background_task")?;
                state.end()
            }
            Self::System(source) => source.serialize(serializer),
        }
    }
}

/// A thread event, or turn item, from a newer server. It only advances the cursor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrchestrationV2UnknownThreadStreamEvent {
    pub sequence: u64,
    pub event_type: String,
}

impl Serialize for OrchestrationV2UnknownThreadStreamEvent {
    fn serialize<S: Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
        Err(S::Error::custom(
            "Servers never send unknown thread events.",
        ))
    }
}

impl<'de> Deserialize<'de> for OrchestrationV2UnknownThreadStreamEvent {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Event {
            r#type: String,
            payload: Option<Value>,
        }
        #[derive(Deserialize)]
        struct Wire {
            #[serde(rename = "kind")]
            _kind: lit::Event,
            sequence: u64,
            event: Event,
        }

        let Wire {
            sequence, event, ..
        } = Wire::deserialize(deserializer)?;
        check::int(sequence, &[Rule::SafeInt]).map_err(D::Error::custom)?;
        let unknown = !<OrchestrationV2DomainEvent as Tagged>::knows(Some(&event.r#type))
            || (event.r#type == "turn-item.updated"
                && event
                    .payload
                    .as_ref()
                    .is_some_and(de::has_unknown_tag::<OrchestrationV2TurnItem>));
        if !unknown {
            return Err(D::Error::custom("A known event type must decode in full."));
        }
        Ok(Self {
            sequence,
            event_type: event.r#type,
        })
    }
}

impl de::Row for OrchestrationV2ProjectedTurnItem {
    type Item = OrchestrationV2TurnItem;
}

impl de::Row for OrchestrationV2ProjectedTurnItemJson {
    type Item = OrchestrationV2TurnItem;
}

impl ComposerContextRecord {
    /// The id the message text refers to.
    #[must_use]
    pub fn context_id(&self) -> &str {
        match self {
            Self::Image(record) => record.context_id.as_str(),
            Self::File(record) => record.context_id.as_str(),
            Self::Terminal(record) => record.context_id.as_str(),
            Self::Element(record) => record.context_id.as_str(),
            Self::PreviewAnnotation(record) => record.context_id.as_str(),
            Self::ReviewComment(record) => record.context_id.as_str(),
            Self::Mention(record) => record.context_id.as_str(),
            Self::Skill(record) => record.context_id.as_str(),
            Self::Thread(record) => record.context_id.as_str(),
            Self::Environment(record) => record.context_id.as_str(),
            Self::Response(record) => record.context_id.as_str(),
            Self::Unknown(record) => record.context_id.as_str(),
        }
    }
}
