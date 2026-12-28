//! Prompt links: a `vanish://` address that opens a chat with a text to look over.

use nsh_core::prelude::*;
use vanish_client::prompt_links::{self as links, LinkedPrompt, LinkedRepository};
use vanish_client::{Id, ServerKey};

use crate::live;

/// A project or a chat on one of the servers.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct LinkPlace {
    /// The server it is on.
    pub server: String,
    /// Its id there.
    pub id: String,
}

/// What a link asks for, and where that is.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct OpenedLink {
    /// The text for the message; null only beside a pull request.
    pub prompt: Option<String>,
    /// How many characters nobody could have seen were taken out of the text.
    pub hidden: u32,
    /// The repository as people call it.
    pub repository: Option<String>,
    /// Its page, which also clones it.
    pub repository_url: Option<String>,
    /// The number of a pull request in the repository.
    pub pull_request: Option<u32>,
    /// The provider's canonical page for that pull request.
    pub pull_request_url: Option<String>,
    /// The project that has the repository; null when none has.
    pub project: Option<LinkPlace>,
    /// The chat about the pull request.
    pub chat: Option<LinkPlace>,
    /// The provider to use.
    pub provider: Option<String>,
    /// The model to use.
    pub model: Option<String>,
}

/// An account and one of its models.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct LinkModel {
    /// The account.
    pub instance: String,
    /// The model.
    pub model: String,
    /// False when the model of the link is not there and another one stands in.
    pub exact: bool,
}

fn place((server, id): (ServerKey, Id)) -> LinkPlace {
    LinkPlace {
        server: server.as_str().to_owned(),
        id: id.to_string(),
    }
}

fn split(prompt: Option<LinkedPrompt>) -> (Option<String>, u32) {
    match prompt {
        Some(prompt) => (
            Some(prompt.text),
            u32::try_from(prompt.hidden).unwrap_or(u32::MAX),
        ),
        None => (None, 0),
    }
}

/// Reads and writes links that open a chat with a text.
#[module]
pub struct PromptLinks;

#[module]
impl PromptLinks {
    /// What a link to a new chat asks for, from what follows its `?`. Throws why it cannot be
    /// opened.
    pub fn read(query: String) -> Result<OpenedLink, String> {
        let link = links::read(&query).map_err(|error| error.to_string())?;
        let servers = live::client().map_or_else(Vec::new, |client| client.servers());
        let repository = link.repository.as_ref();
        let pull = repository.zip(link.pull_request);
        let chat = pull.and_then(|(of, number)| links::chat_of(&servers, of, number));
        let project = repository.and_then(|repository| links::project_of(&servers, repository));
        let (prompt, hidden) = split(link.prompt);
        Ok(OpenedLink {
            prompt,
            hidden,
            repository: repository.map(LinkedRepository::name),
            repository_url: repository.map(LinkedRepository::url),
            pull_request: link
                .pull_request
                .and_then(|number| u32::try_from(number).ok()),
            pull_request_url: pull.map(|(of, number)| of.pull_request_url(number)),
            project: project.map(place),
            chat: chat.map(place),
            provider: link.provider,
            model: link.model,
        })
    }

    /// The text that a link to an existing chat carries, from what follows its `?`.
    pub fn read_prompt(query: String) -> Result<Option<LinkText>, String> {
        let prompt = links::read_prompt(&query).map_err(|error| error.to_string())?;
        let (text, hidden) = split(prompt);
        Ok(text.map(|text| LinkText { text, hidden }))
    }

    /// The account and model that a link's words mean on a server; null when none can be used.
    pub fn model(server: String, provider: String, model: Option<String>) -> Option<LinkModel> {
        let server = live::client()?.server(&ServerKey::new(server))?;
        let found = links::model(server.config.as_deref()?, &provider, model.as_deref())?;
        Some(LinkModel {
            instance: found.instance,
            model: found.model,
            exact: found.exact,
        })
    }

    /// A link that opens a new chat with a text; null when the text is too long for one, or empty.
    pub fn write(text: String) -> Option<String> {
        links::write(&text, None, None)
    }

    /// The same with the repository of a project and the model that is chosen.
    pub fn write_with(
        text: String,
        server: String,
        project: Option<String>,
        instance: Option<String>,
        model: Option<String>,
    ) -> Option<String> {
        let server = live::client()?.server(&ServerKey::new(server))?;
        let project = project.and_then(|id| server.chats.projects.get(id.as_str()).cloned());
        let repository = project.and_then(|project| LinkedRepository::of_project(&project));
        let driver = instance.and_then(|instance| {
            let providers = &server.config.as_ref()?.providers;
            let found = providers
                .iter()
                .find(|one| one.instance_id.as_str() == instance)?;
            Some(match found.driver.as_str() {
                "claudeAgent" => "claude".to_owned(),
                driver => driver.to_owned(),
            })
        });
        let model = driver.as_deref().zip(model.as_deref());
        links::write(&text, repository.as_ref(), model)
    }
}

/// A text from a link.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct LinkText {
    /// The text for the message.
    pub text: String,
    /// How many characters nobody could have seen were taken out of it.
    pub hidden: u32,
}
