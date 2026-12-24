// A file or a long text that came with a message, in the right panel.
import { computed, Text, untracked, View } from "nsh";
import { registerCommands, type PanelProps } from "../../shell/api";
import { fileIcon, Icon } from "../../ui";
import { FileContent, fileLook } from "./content";
import { attachedFolder, useDocument } from "./documents";
import type { TextControl } from "./editor";
import { FileActions } from "./header";
import { openFile, saveCopy, workspaceOf } from "./open";

export function AttachmentPanel(props: PanelProps) {
  const at = computed(() => workspaceOf(props.chat));
  const { resource, title: name } = untracked(() => props.surface);
  const folder = attachedFolder(resource!);
  const document = useDocument(() => ({ server: at().server, folder, path: name }));
  const look = fileLook(() => document()?.state() ?? null);
  let text: TextControl | null = null;
  registerCommands([{ id: "preview.find", run: () => text?.find() }]);
  return (
    <View class="min-h-0 flex-1">
      <View class="min-h-10 flex-row items-center gap-2 border-b border-border/60 px-3">
        <Icon name={fileIcon(name)} size="sm" />
        <Text class="min-w-0 flex-1 truncate text-xs font-medium text-foreground">{name}</Text>
        <View class="shrink-0" role="toolbar" accessibilityLabel="File">
          <FileActions document={document()} look={look} />
        </View>
      </View>
      <Each of={document() ? [document()!] : []} key={(shown) => shown.key}>
        {(shown) => (
          <FileContent
            at={at()}
            document={untracked(shown)}
            look={look}
            whole={name}
            onSave={() => void saveCopy(at().server, folder, name)}
            onOpen={(path, { line, endLine, column }) => void openFile(props.chat, path, { line, endLine, column, in: "panel" })}
            control={(next) => (text = next)}
          />
        )}
      </Each>
    </View>
  );
}
