// The dialogs of Git. Mounted beside the card that asked, so that closing it does not close them.
import { cleanup, effect, lifecycle } from "nsh";
import { Checkout, Git, type GitPlace } from "vanish-native";
import { useOwnWindow, windowOf } from "../../ui";
import { gitDialog, closeGitDialog, type GitDialog } from "./actions";
import { CommitDialog } from "./commit-dialog";
import { begin } from "./data";
import { RemotesHost } from "./homes";
import { ApprovalQuestion, DefaultBranchQuestion, LeftWorktreeQuestion, UploadQuestion } from "./questions";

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

/** Once, in the main window. */
export function GitHost() {
  begin();
  lookAgainOnReturn();
  return <GitDialogs />;
}

const askedIn = windowOf(gitDialog);

/** The question asked in its window. Mounted once in each. */
export function GitDialogs() {
  return (
    <>
      <RemotesHost />
      <Questions />
    </>
  );
}

function Questions() {
  const own = useOwnWindow();
  const asked = () => (own(askedIn()) ? gitDialog() : null);
  return (
    <Each of={asked() ? [asked()!] : []} key={(dialog) => dialog}>
      {(dialog) => {
        const shown: GitDialog = dialog();
        if (shown.kind === "commit") return <CommitDialog place={shown.place} folder={folderOf(shown.place)} onClose={closeGitDialog} />;
        if (shown.kind === "question") return <DefaultBranchQuestion ask={shown} />;
        if (shown.kind === "upload") return <UploadQuestion ask={shown} />;
        if (shown.kind === "left") return <LeftWorktreeQuestion ask={shown} />;
        return <ApprovalQuestion ask={shown} />;
      }}
    </Each>
  );
}
