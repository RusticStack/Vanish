// The state of a thread's pull request, wherever the thread is shown. It opens GitHub.
import { openUrl } from "nsh";
import { Badge, toast, type BadgeVariant, type IconName, type IconTone } from "../ui";
import type { PullRequestState } from "./client";

type Shown = Pick<PullRequestState, "state" | "checks">;

const marks: Record<PullRequestState["state"], { icon: IconName; tone: IconTone }> = {
  open: { icon: "git-pull-request", tone: "success" },
  draft: { icon: "git-pull-request-draft", tone: "muted" },
  merged: { icon: "git-merge", tone: "info" },
  closed: { icon: "git-pull-request-closed", tone: "destructive" },
};
/** Its state as an icon, for a list. */
export const pullRequestMark = (state: PullRequestState["state"]) => marks[state];
/** "open, checks failing". */
export const pullRequestWords = (pullRequest: Shown) => shown(pullRequest).words;

function shown(pullRequest: Shown): { variant: BadgeVariant; words: string } {
  if (pullRequest.state === "merged") return { variant: "info", words: "merged" };
  if (pullRequest.state === "closed") return { variant: "outline", words: "closed" };
  const open = pullRequest.state === "draft" ? "draft" : "open";
  if (pullRequest.checks === "failing") return { variant: "error", words: `${open}, checks failing` };
  if (pullRequest.checks === "pending") return { variant: "warning", words: `${open}, checks running` };
  if (pullRequest.state === "draft") return { variant: "secondary", words: "draft" };
  return { variant: "success", words: pullRequest.checks === "passing" ? "open, checks passed" : "open" };
}

export async function openPullRequest(pullRequest: Pick<PullRequestState, "url">) {
  // The address comes from the server: only a web page is opened.
  const opened = /^https:\/\/[^\s]+$/.test(pullRequest.url) && (await openUrl(pullRequest.url).catch(() => ({ opened: false }))).opened;
  if (!opened) toast({ type: "error", title: "Could not open the pull request" });
}

export function PullRequestBadge(props: { pullRequest: PullRequestState }) {
  return (
    <Badge
      icon="git-pull-request"
      label={`#${props.pullRequest.number}`}
      variant={shown(props.pullRequest).variant}
      hint={`Pull request #${props.pullRequest.number}, ${shown(props.pullRequest).words}: open on GitHub`}
      onPress={() => void openPullRequest(props.pullRequest)}
    />
  );
}
