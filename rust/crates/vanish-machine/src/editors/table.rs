//! The editors Vanish knows and how each takes a file and a position.

use vanish_contracts::EditorId::{self, *};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Style {
    /// `path:line:column`
    DirectPath,
    /// `--goto path:line:column`
    Goto,
    /// `--line 1 --column 0 path`
    JetBrains,
    FileManager,
}

pub(crate) struct Editor {
    pub(crate) id: EditorId,
    pub(crate) commands: &'static [&'static str],
    pub(crate) args: &'static [&'static str],
    /// The names of its folder under Program Files.
    pub(crate) folders: &'static [&'static str],
    pub(crate) style: Style,
}

const fn editor(
    id: EditorId,
    commands: &'static [&'static str],
    folders: &'static [&'static str],
    style: Style,
) -> Editor {
    Editor {
        id,
        commands,
        args: &[],
        folders,
        style,
    }
}

const fn with_args(args: &'static [&'static str], editor: Editor) -> Editor {
    Editor { args, ..editor }
}

/// In the order the clients show them.
pub(crate) static EDITORS: [Editor; 22] = [
    with_args(
        &["--classic"],
        editor(Cursor, &["cursor"], &["Cursor"], Style::Goto),
    ),
    editor(Trae, &["trae"], &["Trae"], Style::Goto),
    // `kiro` on PATH may be the router of the Kiro CLI, which opens the IDE with `ide`.
    with_args(&["ide"], editor(Kiro, &["kiro"], &["Kiro"], Style::Goto)),
    editor(Vscode, &["code"], &["Microsoft VS Code"], Style::Goto),
    editor(
        VscodeInsiders,
        &["code-insiders"],
        &["Microsoft VS Code Insiders"],
        Style::Goto,
    ),
    editor(Vscodium, &["codium"], &["VSCodium"], Style::Goto),
    editor(Zed, &["zed", "zeditor"], &["Zed"], Style::DirectPath),
    editor(
        Antigravity,
        &["antigravity-ide", "agy-ide"],
        &["Antigravity"],
        Style::Goto,
    ),
    editor(Idea, &["idea"], &["IntelliJ IDEA"], Style::JetBrains),
    editor(Aqua, &["aqua"], &["Aqua"], Style::JetBrains),
    editor(Clion, &["clion"], &["CLion"], Style::JetBrains),
    editor(Datagrip, &["datagrip"], &["DataGrip"], Style::JetBrains),
    editor(Dataspell, &["dataspell"], &["DataSpell"], Style::JetBrains),
    editor(Goland, &["goland"], &["GoLand"], Style::JetBrains),
    editor(Phpstorm, &["phpstorm"], &["PhpStorm"], Style::JetBrains),
    editor(Pycharm, &["pycharm"], &["PyCharm"], Style::JetBrains),
    editor(
        Rider,
        &["rider"],
        &["Rider", "JetBrains Rider"],
        Style::JetBrains,
    ),
    editor(Rubymine, &["rubymine"], &["RubyMine"], Style::JetBrains),
    editor(Rustrover, &["rustrover"], &["RustRover"], Style::JetBrains),
    editor(Webstorm, &["webstorm"], &["WebStorm"], Style::JetBrains),
    editor(FileManager, &[], &[], Style::FileManager),
    editor(Devin, &["devin-desktop"], &["Devin"], Style::Goto),
];

pub(crate) fn get(id: EditorId) -> Option<&'static Editor> {
    EDITORS.iter().find(|editor| editor.id == id)
}
