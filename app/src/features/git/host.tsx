// The dialogs of Git. Mounted once, so that closing the card that asked does not close them.
import { Checkout } from "vanish-native";
import { gitDialog, closeGitDialog, type GitDialog } from "./actions";
import { CommitDialog } from "./commit-dialog";
import { begin } from "./data";
import { ApprovalQuestion, DefaultBranchQuestion } from "./questions";

export function GitHost() {
  begin();
  return (
    <Each of={gitDialog() ? [gitDialog()!] : []} key={(dialog) => dialog}>
      {(dialog) => {
        const shown: GitDialog = dialog();
        if (shown.kind === "commit") return <CommitDialog place={shown.place} folder={new Checkout(shown.place).now().folder ?? null} onClose={closeGitDialog} />;
        if (shown.kind === "question") return <DefaultBranchQuestion ask={shown} />;
        return <ApprovalQuestion ask={shown} />;
      }}
    </Each>
  );
}
