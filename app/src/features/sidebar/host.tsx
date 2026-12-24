// What of the threads and projects has to work while the sidebar is hidden.
import { useAgentCommands } from "../../shell/family";
import { AddProjectHost } from "./add-project";
import { CloneNotices } from "./clones";
import { GroupDialog } from "./group-dialog";
import { useThreadCommands } from "./keys";
import { MoveDialog } from "./move-dialog";
import { PullRequestHost } from "./pull-request";
import { RecentThreads } from "./recent";
import { SnoozeDialog } from "./snooze-dialog";
import { useRunningTerminals } from "./terminals";

export function ThreadsHost() {
  useThreadCommands();
  useRunningTerminals();
  useAgentCommands();
  return (
    <>
      <AddProjectHost />
      <CloneNotices />
      <PullRequestHost />
      <GroupDialog />
      <MoveDialog />
      <SnoozeDialog />
      <RecentThreads />
    </>
  );
}
