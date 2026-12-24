// The text of an attached file, such as a long text that was pasted.
import { signal, Text, untracked, View, windowSize } from "nsh";
import { Editor } from "nsh/base";
import { Dialog } from "../../ui";
import { codeFont } from "../../shell/api";
import type { Attachment, Files } from "./data";
import { sizeText } from "./logic";

const ROW = 20;

export function TextFileDialog(props: { file: Attachment | null; read: Files["fileText"]; onClose: () => void }) {
  return (
    <If when={props.file}>
      {(file) => {
        const { id, name, sizeBytes } = untracked(file);
        const read = signal<{ text: string; cut: boolean } | string | null>(null);
        untracked(() => props.read)(id).then(read.set, (error) => read.set(error instanceof Error ? error.message : String(error)));
        const problem = () => (typeof read() === "string" ? (read() as string) : null);
        const shown = () => (typeof read() === "object" ? (read() as { text: string; cut: boolean } | null) : null);
        return (
          <Dialog open onOpenChange={(open) => !open && props.onClose()} title={name} description={sizeText(sizeBytes)} size="xl" testID="text-file">
            <If when={problem()}>{(text) => <Text class="text-sm text-muted-foreground" role="alert">{text()}</Text>}</If>
            <If when={shown()}>
              {(content) => (
                <View class="gap-2">
                  <View class="overflow-hidden rounded-lg border border-border bg-background px-2.5 py-2">
                    <Editor
                      defaultValue={content().text}
                      readOnly
                      autoFocus
                      highlighting={false}
                      softWrap
                      lineNumbers={false}
                      folding={false}
                      activeLine={false}
                      indentGuides={false}
                      scrollBeyondLastLine={false}
                      minRows={3}
                      maxRows={Math.max(8, Math.floor((windowSize().height * 0.6) / ROW))}
                      fontFamily={codeFont().fontFamily}
                      fontSize={13}
                      lineHeight={ROW}
                      accessibilityLabel={`Text of ${name}`}
                    />
                  </View>
                  <If when={content().cut}><Text class="text-xs text-muted-foreground">The file goes on. The agent gets all of it.</Text></If>
                </View>
              )}
            </If>
          </Dialog>
        );
      }}
    </If>
  );
}
