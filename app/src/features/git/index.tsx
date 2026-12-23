// Git in the app. The shell hands these to the thread panel and the composer (../../shell/git).
import { View } from "nsh";
import { Button } from "../../ui";
import { findThread, type ChatProps, type ChatRef } from "../../shell/api";
import { setWorkspaceChoice, workspaceChoice } from "./workspace";

export { clearWorkspaceChoice, setWorkspaceChoice, workspaceChoice, type WorkspaceChoice } from "./workspace";

export interface GitPickerProps extends ChatProps {
  /** `composer`: a small button in the strip at the composer. `panel`: a full row of the thread panel's card. */
  layout?: "composer" | "panel";
  /** The picker closed: put the focus back into the composer. */
  onClose?: () => void;
}

/** Branch, commit, push and pull of the chat's checkout. Draws nothing where there is no repository. */
export function GitSection(props: { chat: ChatRef }) {
  return (
    <View class="p-1">
      <BranchPicker chat={props.chat} server={props.chat.server} projectId={findThread(props.chat)?.projectId ?? null} layout="panel" />
    </View>
  );
}

/** The branch: of the chat's checkout, or the one a new chat starts from. */
export function BranchPicker(props: GitPickerProps) {
  const name = () => (props.chat ? findThread(props.chat)?.branch : workspaceChoice(props.server, props.projectId).branch) ?? "main";
  return <Button variant="ghost-muted" size={props.layout === "panel" ? "sm" : "xs"} icon="git-branch" label={name()} accessibilityLabel={`Branch: ${name()}`} />;
}

/** The project's folder, the last worktree or a new worktree. Fixed once a chat has started. */
export function WorkspacePicker(props: GitPickerProps) {
  const mode = () => workspaceChoice(props.server, props.projectId).mode;
  const label = () => (mode() === "worktree" ? "New worktree" : "Local checkout");
  return (
    <Button
      variant="ghost-muted"
      size={props.layout === "panel" ? "sm" : "xs"}
      icon="folder"
      label={label()}
      accessibilityLabel={`Workspace: ${label()}`}
      disabled={props.chat !== null}
      onPress={() => setWorkspaceChoice(props.server, props.projectId, { mode: mode() === "worktree" ? "local" : "worktree" })}
    />
  );
}
