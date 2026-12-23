// Adding a project: a folder of a server, a clone of a repository, or a new folder.
// A stub: the props are final, choosing comes next.
import { Text } from "nsh";
import { Button, Dialog } from "../../ui";

export interface AddedProject {
  server: string;
  projectId: string;
}

export interface AddProjectProps {
  open: boolean;
  /** The server whose folders are shown; left out, the one of this computer. */
  server?: string;
  /** What it opens with. Default "folder"; the user can go to the others from there. */
  start?: "folder" | "clone" | "new";
  /** It is there now, or was already: a folder that is a project is not added twice. */
  onAdded: (project: AddedProject) => void;
  /** Asked to close, also after `onAdded`: set `open` to false. */
  onClose: () => void;
}

export function AddProjectDialog(props: AddProjectProps) {
  return (
    <Dialog
      open={props.open}
      title="Add project"
      onOpenChange={(open) => !open && props.onClose()}
      footer={<Button variant="outline" label="Cancel" onPress={() => props.onClose()} />}
    >
      <Text class="text-sm text-muted-foreground">Choosing a folder is not built yet.</Text>
    </Dialog>
  );
}
