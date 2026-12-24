// A Jupyter notebook: its cells and the outputs saved with them. Rust reads the file; nothing in it runs.
import { computed, Image, List, signal, Text, View } from "nsh";
import { TextView } from "nsh/base";
import type { NotebookCell, NotebookOutput } from "vanish-native";
import { CodeBlock } from "../../ui";
import { setting } from "../../shell/api";
import type { Document } from "./documents";
import { markdownParts } from "./markdown";
import { Strip } from "./notices";
import { counted, sizeText } from "./paths";

export function NotebookView(props: { document: Document }) {
  const { rust, state } = props.document;
  const notebook = computed(() => state().notebook);
  const language = () => notebook()?.language ?? "text";
  const cells = computed(() => {
    const { generation } = state();
    return { length: notebook()?.cells ?? 0, at: (index: number) => ({ index, generation }) };
  });
  return (
    <View class="min-h-0 flex-1">
      <Strip text={`${counted(notebook()?.cells ?? 0, "cell")} · ${language()} · ${sizeText(state().bytes)}`} />
      <Strip text="Saved outputs only. Code is never executed." />
      <List
        each={cells()}
        keyExtractor={(item) => String(item.index)}
        class="min-h-0 flex-1"
        contentClass="py-3"
        estimatedItemSize={160}
        role="region"
        accessibilityLabel={`${props.document.path}, rendered`}
        empty={<Text class="p-6 text-sm text-muted-foreground">This notebook is empty.</Text>}
      >
        {(item) => <Cell cell={rust.notebookCell(item().index)} number={item().index + 1} language={language()} />}
      </List>
    </View>
  );
}

function Cell(props: { cell: NotebookCell | null | undefined; number: number; language: string }) {
  const name = () => (props.cell?.kind === "code" ? props.language : (props.cell?.kind ?? ""));
  const source = () => props.cell?.source ?? "";
  return (
    <View class="mx-auto w-full max-w-4xl px-5 py-2.5">
      <View class="overflow-hidden rounded-md border border-border/60" role="group" accessibilityLabel={`Cell ${props.number}`}>
        <If
          when={props.cell?.kind === "code" && source().trim() !== ""}
          else={
            <View>
              <View class="border-b border-border/60 bg-muted/30 px-3 py-1.5">
                <Text class="text-xs text-muted-foreground">{`${name()} · ${props.number}`}</Text>
              </View>
              <If when={props.cell?.kind === "markdown"} else={<Words text={source()} />}>
                <View class="px-4 py-3">
                  <TextView
                    markdown={source()}
                    options={{ math: setting("mathRenderingEnabled") }}
                    classes={markdownParts}
                    selectable
                    renderCodeBlock={(block) => <CodeBlock code={block.code} language={block.language} />}
                    renderImage={(image) => <Picture src={image.src} name={image.alt ?? "Image"} />}
                  />
                </View>
              </If>
            </View>
          }
        >
          <CodeBlock class="rounded-none border-0" code={source()} language={props.language} title={`${name()} · ${props.number}`} />
        </If>
        <Each of={props.cell?.outputs ?? []} key={(_, index) => index}>
          {(output: () => NotebookOutput) => (
            <View class="border-t border-border/60">
              <If when={output().image} else={<Words text={output().text ?? ""} />}>
                {(src) => (
                  <View class="p-4">
                    <Picture src={src()} name={`Cell ${props.number} output`} />
                  </View>
                )}
              </If>
            </View>
          )}
        </Each>
      </View>
    </View>
  );
}

function Words(props: { text: string }) {
  return (
    <If when={props.text.trim()}>
      <View class="p-4" selectable>
        <Text class="font-mono text-xs text-foreground">{props.text.replace(/\n$/, "")}</Text>
      </View>
    </If>
  );
}

/** Only pictures that are in the notebook itself: a saved one loads nothing from elsewhere. */
function Picture(props: { src: string; name: string }) {
  const failed = signal(false);
  return (
    <If when={props.src.startsWith("data:image/") && !failed()} else={<Text class="text-xs text-muted-foreground">{`Image unavailable · ${props.name}`}</Text>}>
      <Image src={props.src} class="max-h-96 max-w-full self-start object-contain" accessibilityLabel={props.name} onError={() => failed.set(true)} />
    </If>
  );
}
