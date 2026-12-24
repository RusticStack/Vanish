import { keyboardFrame, safeArea, Text, View, type JSX } from "nsh";
import { Sheet as Base } from "nsh/base";
import { Button } from "./button";
import { cx, sheetGrabber } from "./cx";
import { CoversWindow } from "./focus";
import { onPhone } from "./form";

/** A sheet from the bottom, as wide as the phone. It ends above the keyboard and goes with a swipe down or back. */
export function BottomSheet(props: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  /** It is gone. */
  onClosed?: () => void;
  title: string;
  /** Shows the title; without it only screen readers hear it. */
  heading?: boolean;
  description?: string;
  /** Always as tall as it can be: for lists and files. */
  tall?: boolean;
  dismissible?: boolean;
  padding?: string;
  children?: JSX.Element;
  footer?: JSX.Element;
  testID?: string;
}) {
  const leave = () => props.dismissible ?? true;
  return (
    <Base
      open={props.open}
      side="bottom"
      accessibilityLabel={props.title}
      onOpenChange={(event) => props.onOpenChange(event.open)}
      onClose={() => props.onClosed?.()}
      closeOnSwipe={leave()}
      closeOnEscape={leave()}
      closeOnBackdropPress={leave()}
      testID={props.testID}
      backdropClass="bg-backdrop"
      popupClass={cx("mx-auto w-full max-w-160 overflow-hidden rounded-t-2xl border-t border-border bg-popover text-popover-foreground", props.tall ? "h-[92%]" : "max-h-[92%]")}
    >
      <CoversWindow />
      <If when={leave()} else={<View class="h-4" />}>
        <View class={sheetGrabber} />
      </If>
      <If when={props.heading}>
        <View class="gap-1 px-5 pb-3 pt-1">
          <Text class="text-lg font-semibold text-popover-foreground" role="header">
            {props.title}
          </Text>
          <If when={props.description}>{(description) => <Text class="text-sm text-muted-foreground">{description()}</Text>}</If>
        </View>
      </If>
      <View class={cx(props.tall ? "min-h-0 flex-1" : "min-h-0 shrink", props.padding)}>{props.children}</View>
      <If when={props.footer}>{(footer) => <View class="flex-row flex-wrap justify-end gap-2 px-5 pt-4">{footer()}</View>}</If>
      {/* The keyboard covers the system's bar already. */}
      <View style={{ height: keyboardFrame().height > 0 ? 16 : safeArea().bottom + 16 }} />
    </Base>
  );
}

export interface SheetProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  title: string;
  side?: "left" | "right" | "top" | "bottom";
  /** Draws no header: the content brings its own. */
  bare?: boolean;
  children?: JSX.Element;
  class?: string;
}

/** A panel that slides in from an edge over the app; on a phone always from the bottom. */
export function Sheet(props: SheetProps) {
  return onPhone() ? (
    <BottomSheet open={props.open} onOpenChange={props.onOpenChange} title={props.title} heading={!props.bare} tall>
      {props.children}
    </BottomSheet>
  ) : (
    <SideSheet {...props} />
  );
}

function SideSheet(props: SheetProps) {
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
      <CoversWindow />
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
