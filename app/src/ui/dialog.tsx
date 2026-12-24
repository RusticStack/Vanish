import { Text, View, type JSX } from "nsh";
import { Dialog as Base } from "nsh/base";
import { Button, type ButtonVariant } from "./button";
import { cx } from "./cx";
import { CoversWindow } from "./focus";
import { onPhone } from "./form";
import { BottomSheet } from "./sheet";

const widths = { sm: "w-96", md: "w-112", lg: "w-128", xl: "w-160", command: "w-144" };

export interface DialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  title: string;
  description?: string;
  children?: JSX.Element;
  /** The buttons, Cancel first and the main action last. */
  footer?: JSX.Element;
  size?: keyof typeof widths;
  /** False while leaving would lose work: Escape and the backdrop do nothing. */
  dismissible?: boolean;
  testID?: string;
}

const surface =
  "max-h-[90%] max-w-[92%] overflow-hidden rounded-2xl border border-border bg-popover text-popover-foreground shadow-dialog";

/** A task that takes over until it is done or dismissed; on a phone a sheet at the bottom. */
export function Dialog(props: DialogProps) {
  return onPhone() ? (
    <BottomSheet
      open={props.open}
      onOpenChange={props.onOpenChange}
      title={props.title}
      heading
      description={props.description}
      dismissible={props.dismissible}
      padding="gap-4 px-5"
      footer={props.footer}
      testID={props.testID}
    >
      {props.children}
    </BottomSheet>
  ) : (
    <Window {...props} />
  );
}

function Window(props: DialogProps) {
  return (
    <Base
      open={props.open}
      onOpenChange={(event) => props.onOpenChange(event.open)}
      animation="fade"
      accessibilityLabel={props.title}
      accessibilityDescription={props.description}
      backdropClass="bg-backdrop"
      class={cx("m-auto", surface, widths[props.size ?? "md"])}
      testID={props.testID}
      closeOnEscape={props.dismissible ?? true}
      closeOnBackdropPress={props.dismissible ?? true}
    >
      <CoversWindow />
      <View class="flex-row items-start gap-3 px-6 pt-5">
        <View class="min-w-0 flex-1 gap-2">
          <Text class="text-lg font-semibold text-popover-foreground" role="header">
            {props.title}
          </Text>
          <If when={props.description}>{(description) => <Text class="text-sm text-muted-foreground">{description()}</Text>}</If>
        </View>
        <If when={props.dismissible ?? true}>
          <Button variant="ghost" size="icon-xs" icon="x" accessibilityLabel="Close" onPress={() => props.onOpenChange(false)} />
        </If>
      </View>
      <View class="min-h-0 shrink gap-4 px-6 py-4">{props.children}</View>
      <If when={props.footer}>
        {(footer) => <View class="flex-row justify-end gap-2 border-t border-border bg-muted px-6 py-4">{footer()}</View>}
      </If>
    </Base>
  );
}

/** One thing to look at closely, over most of the window. It draws its own content up to the edges. */
export function LargeDialog(props: { open: boolean; onClose: () => void; title: string; actions?: JSX.Element; children: JSX.Element }) {
  return (
    <Base
      statusBar={{ foreground: "light" }}
      open={props.open}
      onOpenChange={(event) => {
        if (!event.open) props.onClose();
      }}
      animation="fade"
      accessibilityLabel={props.title}
      backdropClass="bg-backdrop"
      class={
        onPhone()
          ? "h-full w-full bg-background pb-[env(safe-area-inset-bottom)] pt-[env(safe-area-inset-top)] text-foreground"
          : "m-auto h-[85%] max-h-224 w-256 max-w-[92%] overflow-hidden rounded-2xl border border-border bg-background text-foreground shadow-dialog"
      }
    >
      <CoversWindow />
      <View class="flex-row items-center gap-1 px-3 py-2">
        <Text class="min-w-0 flex-1 truncate text-sm font-medium text-foreground" role="header">
          {props.title}
        </Text>
        {props.actions}
        <Button variant="ghost" size="icon-xs" icon="x" accessibilityLabel="Close" onPress={() => props.onClose()} />
      </View>
      {props.children}
    </Base>
  );
}

export interface AlertDialogProps {
  open: boolean;
  title: string;
  description?: string;
  cancelLabel?: string;
  confirmLabel: string;
  confirmVariant?: ButtonVariant;
  onConfirm: () => void;
  onCancel: () => void;
}

/** A question that must be answered: the backdrop does not dismiss it, Escape cancels. */
export function AlertDialog(props: AlertDialogProps) {
  return (
    <Base
      open={props.open}
      onOpenChange={(event) => {
        if (!event.open) props.onCancel();
      }}
      animation="fade"
      role="alertdialog"
      accessibilityLabel={props.title}
      accessibilityDescription={props.description}
      backdropClass="bg-backdrop"
      closeOnBackdropPress={false}
      class={cx("m-auto w-128", surface)}
    >
      <CoversWindow />
      <View class="gap-2 p-6">
        <Text class="text-lg font-semibold text-popover-foreground" role="header">
          {props.title}
        </Text>
        <If when={props.description}>{(description) => <Text class="text-sm text-muted-foreground">{description()}</Text>}</If>
      </View>
      <View class="flex-row justify-end gap-2 border-t border-border bg-muted px-6 py-4">
        <Button variant="outline" label={props.cancelLabel ?? "Cancel"} onPress={props.onCancel} />
        <Button variant={props.confirmVariant ?? "default"} label={props.confirmLabel} onPress={props.onConfirm} />
      </View>
    </Base>
  );
}
