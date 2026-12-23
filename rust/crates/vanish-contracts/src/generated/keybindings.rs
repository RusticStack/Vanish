//! Types of `packages/contracts/src/keybindings.ts`.

use crate::check::{self, Rule};
use crate::de;
use crate::lit;
#[allow(unused_imports)]
use crate::*;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum KeybindingCommand {
    Member0(KeybindingCommandMember0),
    #[serde(deserialize_with = "de_string")]
    Member1(String),
}

string_enum! {
pub enum KeybindingCommandMember0 {
WorkspaceFocusNext = "workspace.focusNext",
WorkspaceFocusPrevious = "workspace.focusPrevious",
SidebarToggle = "sidebar.toggle",
NavigationBack = "navigation.back",
NavigationForward = "navigation.forward",
TerminalToggle = "terminal.toggle",
TerminalSplit = "terminal.split",
TerminalSplitVertical = "terminal.splitVertical",
TerminalNew = "terminal.new",
TerminalClose = "terminal.close",
TerminalPrevious = "terminal.previous",
TerminalNext = "terminal.next",
RightPanelToggle = "rightPanel.toggle",
RightPanelNew = "rightPanel.new",
ThreadPanelToggle = "threadPanel.toggle",
RightPanelToggleMaximized = "rightPanel.toggleMaximized",
RightPanelClose = "rightPanel.close",
ViewReopenClosed = "view.reopenClosed",
PullRequestCopyNumber = "pullRequest.copyNumber",
DiffToggle = "diff.toggle",
PreviewToggle = "preview.toggle",
PreviewRefresh = "preview.refresh",
PreviewFocusUrl = "preview.focusUrl",
PreviewZoomIn = "preview.zoomIn",
PreviewZoomOut = "preview.zoomOut",
PreviewResetZoom = "preview.resetZoom",
PreviewFind = "preview.find",
CommandPaletteToggle = "commandPalette.toggle",
FilePickerToggle = "filePicker.toggle",
ProjectSearchToggle = "projectSearch.toggle",
UsageOpen = "usage.open",
ThemeSelect = "theme.select",
AppearanceCycle = "appearance.cycle",
ThemeEditorToggle = "themeEditor.toggle",
ComposerStash = "composer.stash",
ComposerSendAlternate = "composer.sendAlternate",
ComposerSendBackground = "composer.sendBackground",
ComposerSendAndNewThread = "composer.sendAndNewThread",
ComposerSendAndNextThread = "composer.sendAndNextThread",
ComposerHost = "composer.host",
ComposerCycleHost = "composer.cycleHost",
ComposerEffort = "composer.effort",
ComposerIncreaseEffort = "composer.increaseEffort",
ComposerDecreaseEffort = "composer.decreaseEffort",
ComposerMode = "composer.mode",
ComposerWorkspace = "composer.workspace",
ComposerPreviousWorktree = "composer.previousWorktree",
ComposerBranch = "composer.branch",
ChatNew = "chat.new",
ChatNewLocal = "chat.newLocal",
ChatNewWithoutProject = "chat.newWithoutProject",
ChatFind = "chat.find",
ChatCiteSelection = "chat.citeSelection",
EditorOpenFavorite = "editor.openFavorite",
UsageCost = "usage.cost",
UsageTokens = "usage.tokens",
UsageLimits = "usage.limits",
UsagePeriodDay = "usage.period.day",
UsagePeriodWeek = "usage.period.week",
UsagePeriodMonth = "usage.period.month",
UsagePeriodQuarter = "usage.period.quarter",
ModelPickerToggle = "modelPicker.toggle",
ModelPickerPreviousProvider = "modelPicker.previousProvider",
ModelPickerNextProvider = "modelPicker.nextProvider",
ModelPickerJump1 = "modelPicker.jump.1",
ModelPickerJump2 = "modelPicker.jump.2",
ModelPickerJump3 = "modelPicker.jump.3",
ModelPickerJump4 = "modelPicker.jump.4",
ModelPickerJump5 = "modelPicker.jump.5",
ModelPickerJump6 = "modelPicker.jump.6",
ModelPickerJump7 = "modelPicker.jump.7",
ModelPickerJump8 = "modelPicker.jump.8",
ModelPickerJump9 = "modelPicker.jump.9",
ThreadStop = "thread.stop",
ThreadSteerQueuedMessage = "thread.steerQueuedMessage",
ThreadEditQueuedMessage = "thread.editQueuedMessage",
ThreadPrevious = "thread.previous",
ThreadNext = "thread.next",
ThreadPreviousTurn = "thread.previousTurn",
ThreadNextTurn = "thread.nextTurn",
ThreadRecentNext = "thread.recent.next",
ThreadRecentPrevious = "thread.recent.previous",
ThreadCopyReference = "thread.copyReference",
ThreadToggleRead = "thread.toggleRead",
ThreadSettle = "thread.settle",
ThreadPin = "thread.pin",
ThreadPopout = "thread.popout",
ThreadRegenerateTitle = "thread.regenerateTitle",
ThreadUndo = "thread.undo",
ThreadJump1 = "thread.jump.1",
ThreadJump2 = "thread.jump.2",
ThreadJump3 = "thread.jump.3",
ThreadJump4 = "thread.jump.4",
ThreadJump5 = "thread.jump.5",
ThreadJump6 = "thread.jump.6",
ThreadJump7 = "thread.jump.7",
ThreadJump8 = "thread.jump.8",
ThreadJump9 = "thread.jump.9",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeybindingRule {
    #[serde(deserialize_with = "de_string_2")]
    pub key: String,
    pub command: KeybindingCommand,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub when: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeybindingShortcut {
    #[serde(deserialize_with = "de_string_3")]
    pub key: String,
    pub meta_key: bool,
    pub ctrl_key: bool,
    pub shift_key: bool,
    pub alt_key: bool,
    pub mod_key: bool,
}

tagged_union! {
pub enum KeybindingWhenNode: "type" {
Identifier(KeybindingWhenNodeIdentifier) = Some("identifier"),
Not(Box<KeybindingWhenNodeNot>) = Some("not"),
And(Box<KeybindingWhenNodeAnd>) = Some("and"),
Or(Box<KeybindingWhenNodeOr>) = Some("or"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeybindingWhenNodeIdentifier {
    pub r#type: lit::Identifier,
    #[serde(deserialize_with = "de_string_4")]
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeybindingWhenNodeNot {
    pub r#type: lit::Not,
    pub node: KeybindingWhenNode,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeybindingWhenNodeAnd {
    pub r#type: lit::And,
    pub left: KeybindingWhenNode,
    pub right: KeybindingWhenNode,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeybindingWhenNodeOr {
    pub r#type: lit::Or,
    pub left: KeybindingWhenNode,
    pub right: KeybindingWhenNode,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeybindingsConfigError {
    #[serde(rename = "_tag")]
    pub tag: lit::KeybindingsConfigParseError,
    pub config_path: String,
    pub detail: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub cause: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewForwardedShortcut {
    pub command: KeybindingCommand,
    pub shortcut: KeybindingShortcut,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedKeybindingRule {
    pub command: KeybindingCommand,
    pub shortcut: KeybindingShortcut,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when_ast: Option<KeybindingWhenNode>,
}

pub type KeybindingValue = String;

pub type KeybindingWhen = String;

pub type KeybindingsConfig = Vec<KeybindingRule>;

pub type ResolvedKeybindingsConfig = Vec<ResolvedKeybindingRule>;

pub type ScriptRunCommandPattern = String;

fn check_string(v: &mut String) -> check::Checked {
    check::text(
        v,
        &[Rule::Pattern("^script\\.[a-z0-9][a-z0-9-]{0,23}\\.run$")],
    )?;
    Ok(())
}

fn de_string<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_2(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::Min(1), Rule::Max(64)])?;
    Ok(())
}

fn de_string_2<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Trim, Rule::Min(1), Rule::Max(256)])?;
    }
    Ok(())
}

fn de_option_string<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_3(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Min(1), Rule::Max(64)])?;
    Ok(())
}

fn de_string_3<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_3(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_4(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Min(1)])?;
    Ok(())
}

fn de_string_4<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_4(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}
