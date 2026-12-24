// What of the threads and projects has to work while the sidebar is hidden.
import { AddProjectHost } from "./add-project";
import { useThreadCommands } from "./keys";
import { SnoozeDialog } from "./snooze-dialog";

export function ThreadsHost() {
  useThreadCommands();
  return (
    <>
      <AddProjectHost />
      <SnoozeDialog />
    </>
  );
}
