// A part of a page that the search leads to. Rows of the catalogue do this themselves.
import { effect, View, type JSX, type ViewRef } from "nsh";
import { revealed } from "./reveal";

export function Target(props: { id: string; children: JSX.Element }) {
  let node: ViewRef | null = null;
  effect(() => {
    if (revealed() === props.id) node?.reveal({ vertical: "start" });
  });
  return (
    <View
      class="gap-7"
      ref={(ref) => {
        node = ref;
      }}
    >
      {props.children}
    </View>
  );
}
