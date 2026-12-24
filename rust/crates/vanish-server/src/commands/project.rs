//! `vanish project`: the projects of the running server.

use vanish_contracts::{
    CommandId, ProjectAddedFoldersItem, ProjectId, ProjectMutation, ProjectMutationProjectCreate,
    ProjectMutationProjectDelete, ProjectMutationProjectUpdate, methods as m,
};
use vanish_core::sessions::bridge::grapheme_prefix;
use vanish_workspace::paths;

use super::args::{Args, BASE_DIR, Command, JSON, Word, many, switch, value, word};
use super::folders::{self, Project};
use super::link::Server;
use super::tools::Tools;
use super::{Failure, Outcome, say, say_json};

/// The longest name of a folder a project also covers.
const FOLDER_NAME_CHARS: usize = 128;

const PROJECT: Word = word("project", "Project id or its folder");

pub(super) const COMMANDS: &[Command] = &[
    Command {
        name: "project list",
        about: "List the projects",
        words: &[],
        options: &[JSON, BASE_DIR],
        run: |args| Box::pin(list(args)),
    },
    Command {
        name: "project add",
        about: "Add a folder as a project",
        words: &[word("path", "The folder")],
        options: &[
            value(
                "title",
                "TEXT",
                "Title of the project (default: the folder's name)",
            ),
            many(
                "track",
                "FOLDER",
                "A folder outside the path that the project also works in; repositories inside the \
                 path are found without it. May be repeated",
            ),
            BASE_DIR,
        ],
        run: |args| Box::pin(add(args)),
    },
    Command {
        name: "project rename",
        about: "Rename a project",
        words: &[PROJECT, word("title", "The new title")],
        options: &[BASE_DIR],
        run: |args| Box::pin(rename(args)),
    },
    Command {
        name: "project remove",
        about: "Remove a project; its folder stays",
        words: &[PROJECT],
        options: &[
            switch(
                "force",
                "Also when it has threads, which are deleted with it",
            ),
            BASE_DIR,
        ],
        run: |args| Box::pin(remove(args)),
    },
];

async fn list(args: &Args) -> Outcome {
    let projects = folders::projects(&Tools::open(args).await?).await?;
    if args.json() {
        return say_json(&projects);
    }
    for project in projects {
        let archived = project.archived_at.map_or("", |_| "  (archived)");
        say(format!(
            "{}  {}  {}{archived}",
            project.id, project.title, project.workspace_root
        ));
    }
    Ok(())
}

fn new_command() -> Result<CommandId, Failure> {
    let id = crate::ids::uuid().map_err(|error| Failure::new(error.to_string()))?;
    CommandId::new(id).map_err(|error| Failure::new(error.to_string()))
}

fn title(text: &str) -> Result<String, Failure> {
    match text.trim() {
        "" => Err(Failure::new("The title of a project cannot be empty.")),
        text => Ok(text.to_owned()),
    }
}

/// The projects as they are, and a connection to change them.
struct Projects {
    all: Vec<Project>,
    wire: super::link::Wire,
}

impl Projects {
    async fn open(args: &Args) -> Result<Self, Failure> {
        Ok(Self {
            all: folders::projects(&Tools::open(args).await?).await?,
            wire: Server::find(args)?.rpc().await?,
        })
    }

    fn named(&self, name: &str) -> Result<Project, Failure> {
        folders::named(&self.all, name)?
            .ok_or_else(|| Failure::new(format!("No project found for '{name}'.")))
    }

    async fn change(&self, change: ProjectMutation) -> Result<vanish_contracts::Project, Failure> {
        self.wire.call::<m::ProjectsMutate>(&change).await
    }
}

fn update(id: ProjectId) -> Result<ProjectMutationProjectUpdate, Failure> {
    let update = serde_json::json!({
        "type": "project.update",
        "commandId": new_command()?,
        "projectId": id,
    });
    serde_json::from_value(update).map_err(|error| Failure::new(error.to_string()))
}

fn covers(count: usize) -> String {
    match count {
        1 => "1 other folder".to_owned(),
        count => format!("{count} other folders"),
    }
}

async fn add(args: &Args) -> Outcome {
    if args.word("path").trim().is_empty()
        || args.values("track").any(|path| path.trim().is_empty())
    {
        return Err(Failure::new("The path of a folder cannot be empty."));
    }
    let root = folders::typed(args.word("path"))?;
    if !std::path::Path::new(&root).is_dir() {
        return Err(Failure::new(format!("There is no folder {root}.")));
    }
    // Stored without the white space, it would name another folder.
    if root.trim_end() != root {
        return Err(Failure::new(
            "The path of a project cannot end in white space. Rename the folder first.",
        ));
    }
    let given_title = args.value("title").map(title).transpose()?;
    let mut tracked: Vec<ProjectAddedFoldersItem> = Vec::new();
    for path in args.values("track") {
        let path = folders::typed(path)?;
        let name = Some(paths::basename(&path).trim()).filter(|name| !name.is_empty());
        let name = grapheme_prefix(name.unwrap_or(&path), FOLDER_NAME_CHARS)
            .trim()
            .to_owned();
        if !tracked.iter().any(|known| known.path == path) {
            tracked.push(ProjectAddedFoldersItem { path, name });
        }
    }

    let projects = Projects::open(args).await?;
    match folders::named(&projects.all, &root)? {
        Some(known) if known.archived_at.is_none() => {
            return Err(Failure::new(format!(
                "{root} is the project {} ({}) already.",
                known.id, known.title
            )));
        }
        // Adding an archived project's folder brings the project back, as in the app.
        Some(known) => {
            let mut change = update(known.id.clone())?;
            change.archived = Some(false);
            change.title.clone_from(&given_title);
            let added = known.tracked_folders.iter();
            let added = added.filter(|folder| folder.discovered != Some(true));
            let mut kept: Vec<ProjectAddedFoldersItem> = added
                .map(|folder| ProjectAddedFoldersItem {
                    path: folder.path.clone(),
                    name: folder.name.clone(),
                })
                .collect();
            tracked.retain(|folder| !kept.iter().any(|known| known.path == folder.path));
            let more = tracked.len();
            if more > 0 {
                kept.append(&mut tracked);
                change.tracked_folders = Some(kept);
            }
            projects
                .change(ProjectMutation::ProjectUpdate(Box::new(change)))
                .await?;
            let title = given_title.unwrap_or(known.title);
            let mut done = format!("Brought project {} ({title}) back at {root}.", known.id);
            if more > 0 {
                done.push_str(&format!(" It now also covers {}.", covers(more)));
            }
            say(done);
            return Ok(());
        }
        None => {}
    }

    let title = match given_title {
        Some(title) => title,
        None => Some(paths::basename(&root).trim())
            .filter(|name| !name.is_empty())
            .unwrap_or("project")
            .to_owned(),
    };
    let id = crate::ids::uuid().map_err(|error| Failure::new(error.to_string()))?;
    let id = ProjectId::new(id).map_err(|error| Failure::new(error.to_string()))?;
    let create = ProjectMutationProjectCreate {
        r#type: Default::default(),
        command_id: new_command()?,
        project_id: id.clone(),
        title,
        workspace_root: root,
        create_workspace_root_if_missing: None,
        default_model_selection: None,
        scripts: None,
        // The server finds those inside by itself.
        tracked_folders: (!tracked.is_empty()).then_some(tracked),
    };
    let added = projects
        .change(ProjectMutation::ProjectCreate(Box::new(create)))
        .await?;
    let mut done = format!(
        "Added project {id} ({}) at {}.",
        added.title, added.workspace_root
    );
    let count = added.tracked_folders.map_or(0, |folders| folders.len());
    if count > 0 {
        done.push_str(&format!(" It also covers {}.", covers(count)));
    }
    say(done);
    Ok(())
}

async fn rename(args: &Args) -> Outcome {
    let title = title(args.word("title"))?;
    let projects = Projects::open(args).await?;
    let project = projects.named(args.word("project"))?;
    if project.title == title {
        say(format!("Project {} is called {title} already.", project.id));
        return Ok(());
    }
    let mut change = update(project.id.clone())?;
    change.title = Some(title.clone());
    projects
        .change(ProjectMutation::ProjectUpdate(Box::new(change)))
        .await?;
    say(format!("Renamed project {} to {title}.", project.id));
    Ok(())
}

async fn remove(args: &Args) -> Outcome {
    let projects = Projects::open(args).await?;
    let project = projects.named(args.word("project"))?;
    let delete = ProjectMutationProjectDelete {
        r#type: Default::default(),
        command_id: new_command()?,
        project_id: project.id.clone(),
        force: Some(args.has("force")),
        expected_thread_ids: None,
        snapshot_sequence: None,
    };
    let deleted = projects
        .change(ProjectMutation::ProjectDelete(delete))
        .await;
    if let Err(mut failure) = deleted {
        if failure.says.contains("not empty") {
            failure
                .says
                .push_str(" Pass --force to remove it with its threads.");
        }
        return Err(failure);
    }
    say(format!(
        "Removed project {} ({}).",
        project.id, project.title
    ));
    Ok(())
}
