//! The file a project brings along, read from its folder on the server.

use vanish_client::ServerKey;
use vanish_client::contracts::{ProjectReadFileInput, VanishProjectFile, methods};
use vanish_client::settings::project_file;

use super::area;
use crate::live;

/// What the project has.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum ProjectFile {
    /// No such file, or it is not known yet.
    #[default]
    None,
    /// It is there and cannot be read.
    Broken,
    Read(Box<VanishProjectFile>),
}

/// Reads the file of a project.
pub async fn read(server: ServerKey, project: &str) -> Result<ProjectFile, String> {
    let known = area::known(&server)?;
    let folder = known
        .chats
        .projects
        .values()
        .find(|entry| entry.id.as_str() == project)
        .map(|entry| entry.workspace_root.clone())
        .ok_or_else(|| "This project is not there any more.".to_owned())?;
    let input = ProjectReadFileInput {
        cwd: folder,
        relative_path: project_file::FILE_NAME.to_owned(),
        allow_missing: Some(true),
    };
    let file =
        live::command(|client| client.call::<methods::ProjectsReadFile>(server, &input)).await?;
    if file.exists == Some(false) {
        return Ok(ProjectFile::None);
    }
    Ok(match project_file::read(&file.contents) {
        Some(file) => ProjectFile::Read(Box::new(file)),
        None => ProjectFile::Broken,
    })
}
