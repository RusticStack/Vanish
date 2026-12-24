// The dialogs of Git. Mounted once, so that closing the card that asked does not close them.
import { cleanup, effect, lifecycle } from "nsh";
import { Checkout, Git, type GitPlace } from "vanish-native";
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

/** Files may have changed while the user was in another program. */
function lookAgainOnReturn() {
  let away = false;
  effect(() => {
    if (lifecycle() !== "active") {
      away = true;
      return;
    }
    if (!away) return;
    away = false;
    const timer = setTimeout(() => Git.lookAgain(), 250);
    cleanup(() => clearTimeout(timer));
  });
}

export function GitHost() {
  begin();
  lookAgainOnReturn();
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
