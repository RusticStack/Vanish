// What of the threads and projects has to work while the sidebar is hidden.
import { AddProjectHost } from "./add-project";
import { CloneNotices } from "./clones";
import { GroupDialog } from "./group-dialog";
import { useThreadCommands } from "./keys";
import { MoveDialog } from "./move-dialog";
import { PullRequestHost } from "./pull-request";
import { SnoozeDialog } from "./snooze-dialog";

export function ThreadsHost() {
  useThreadCommands();
  return (
    <>
      <AddProjectHost />
      <CloneNotices />
      <PullRequestHost />
      <GroupDialog />
      <MoveDialog />
      <SnoozeDialog />
    </>
  );
}
