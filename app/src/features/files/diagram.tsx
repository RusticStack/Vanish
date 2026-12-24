// A Mermaid file as the diagram it describes. Rust draws it.
import { effect, signal, untracked } from "nsh";
import { Files } from "vanish-native";
import { Button } from "../../ui";
import type { Document } from "./documents";
import { ImageView } from "./image";
import { LoadingFile, NoPreview } from "./notices";
import { errorText, fileName } from "./paths";

export function DiagramView(props: { document: Document; onSource: () => void }) {
  const { rust, state, path } = props.document;
  const url = signal<string | null>(null);
  const problem = signal<string | null>(null);
  // The diagram on screen stays until the next one is drawn.
  effect(() => {
    state();
    let over = false;
    Files.diagram(untracked(() => rust.markdown())).then(
      (drawn) => {
        if (over) return;
        problem.set(null);
        url.set(drawn);
      },
      (error) => !over && problem.set(errorText(error)),
    );
    return () => (over = true);
  });
  return (
    <If
      when={problem() === null}
      else={
        <NoPreview title="Unable to render diagram" text={problem() ?? ""}>
          <Button variant="outline" size="sm" label="Show source" onPress={() => props.onSource()} />
        </NoPreview>
      }
    >
      <If when={url()} else={<LoadingFile />}>
        {(src) => <ImageView url={src()} name={`${fileName(path)}, rendered`} />}
      </If>
    </If>
  );
}
