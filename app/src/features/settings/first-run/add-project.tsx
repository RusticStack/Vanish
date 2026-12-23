// Stands in for the sidebar's dialog, with its props, until `src/shell/projects.ts` is in this branch.
// Then this file goes and first-run.tsx imports from "../../../shell/projects".
import { Button, Dialog } from "../../../ui";

export interface AddProjectProps {
  open: boolean;
  server?: string;
  start?: "folder" | "clone" | "new";
  onAdded: (project: { server: string; projectId: string }) => void;
  onClose: () => void;
}

export function AddProjectDialog(props: AddProjectProps) {
  return (
    <Dialog
      open={props.open}
      onOpenChange={(open) => {
        if (!open) props.onClose();
      }}
      title="Add project"
      description="Adding a project is not built yet."
      footer={<Button variant="outline" label="Cancel" onPress={props.onClose} />}
    />
  );
}
