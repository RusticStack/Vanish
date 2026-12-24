// The dialogs of Git. Mounted once, so that closing the card that asked does not close them.
import { Checkout, type GitPlace } from "vanish-native";
import { gitDialog, closeGitDialog, type GitDialog } from "./actions";
import { CommitDialog } from "./commit-dialog";
import { begin } from "./data";
import { ApprovalQuestion, DefaultBranchQuestion } from "./questions";

function folderOf(place: GitPlace) {
  const checkout = new Checkout(place);
  const { folder } = checkout.now();
  checkout.dispose();
  return folder ?? null;
}

export function GitHost() {
  begin();
  return (
    <Each of={gitDialog() ? [gitDialog()!] : []} key={(dialog) => dialog}>
      {(dialog) => {
        const shown: GitDialog = dialog();
        if (shown.kind === "commit") return <CommitDialog place={shown.place} folder={folderOf(shown.place)} onClose={closeGitDialog} />;
        if (shown.kind === "question") return <DefaultBranchQuestion ask={shown} />;
        return <ApprovalQuestion ask={shown} />;
      }}
    </Each>
  );
}
