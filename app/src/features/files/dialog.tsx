// A file over the app: a click on a link in a chat, without touching the side panel.
import { untracked, View } from "nsh";
import { Button, LargeDialog } from "../../ui";
import { dialogFile, openFile } from "./open";
import { fileName } from "./paths";
import { isRendered, setRendered } from "./state";
import { FileSurface } from "./surface";

export function FileDialog() {
  const toPanel = () => {
    const now = untracked(dialogFile);
    if (!now) return;
    if (/\.(md|mdx|markdown|mdown|mkd)$/i.test(now.path)) setRendered("markdown", false, isRendered("markdown", true));
    void openFile(now.at.chat, now.path, { ...now.place, in: "panel", exact: true });
  };
  return (
    <LargeDialog
      open={dialogFile() !== null}
      onClose={() => dialogFile.set(null)}
      title={dialogFile() ? fileName(dialogFile()!.path) : "File"}
      actions={<Button variant="ghost" size="xs" icon="panel-right" label="Open in panel" onPress={toPanel} />}
    >
      <If when={dialogFile()}>
        {(now) => (
          <View class="min-h-0 flex-1">
            <FileSurface
              dialog
              at={now().at}
              path={now().path}
              place={now().place}
              onOpen={(path, { line, endLine, column }) => void openFile(now().at.chat, path, { line, endLine, column, in: "dialog", exact: line === undefined })}
              onFolder={(path) => void openFile(now().at.chat, path || ".", { in: "panel" })}
              onEdit={() => {}}
            />
          </View>
        )}
      </If>
    </LargeDialog>
  );
}
