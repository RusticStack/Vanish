import { Text, View, type JSX } from "nsh";
import { Sheet as Base } from "nsh/base";
import { Button } from "./button";
import { cx } from "./cx";

/** A panel that slides in from an edge over the app. */
export function Sheet(props: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  title: string;
  side?: "left" | "right" | "top" | "bottom";
  /** Draws no header: the content brings its own. */
  bare?: boolean;
  children?: JSX.Element;
  class?: string;
}) {
  const side = () => props.side ?? "right";
  const vertical = () => side() === "left" || side() === "right";
  return (
    <Base
      open={props.open}
      side={side()}
      accessibilityLabel={props.title}
      onOpenChange={(event) => props.onOpenChange(event.open)}
      backdropClass="bg-backdrop"
      popupClass={cx(
        "border-border bg-popover text-popover-foreground shadow-dialog",
        vertical() ? "h-full w-112 max-w-[92%]" : "max-h-[80%] w-full",
        side() === "right" && "border-l",
        side() === "left" && "border-r",
        side() === "top" && "border-b",
        side() === "bottom" && "border-t",
        props.class,
      )}
    >
      <If when={!props.bare}>
        <View class="flex-row items-center gap-3 border-b border-border px-4 py-3">
          <Text class="min-w-0 flex-1 text-base font-semibold truncate" role="header">
            {props.title}
          </Text>
          <Button variant="ghost" size="icon-xs" icon="x" accessibilityLabel="Close" onPress={() => props.onOpenChange(false)} />
        </View>
      </If>
      <View class="min-h-0 flex-1">{props.children}</View>
    </Base>
  );
}
