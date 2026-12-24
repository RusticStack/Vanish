import { Text, View, type InputRef, type JSX } from "nsh";
import { Input as Base } from "nsh/base";
import { cx } from "./cx";
import { trackEditable } from "./focus";
import { onPhone } from "./form";
import { Icon, type IconName } from "./icon";

export type InputSize = "sm" | "compact" | "default" | "lg";

const boxes: Record<InputSize, string> = onPhone()
  ? { sm: "min-h-12 px-3.5 rounded-xl", compact: "min-h-11 px-3 rounded-lg", default: "min-h-12 px-3.5 rounded-xl", lg: "min-h-12 px-3.5 rounded-xl" }
  : { sm: "min-h-7 px-2 rounded-lg", compact: "min-h-7 px-2 rounded-md", default: "min-h-8 px-2.5 rounded-lg", lg: "min-h-9 px-3 rounded-lg" };

export interface InputProps {
  value?: string;
  defaultValue?: string;
  placeholder?: string;
  accessibilityLabel: string;
  size?: InputSize;
  icon?: IconName;
  /** Content after the text, inside the box. */
  trailing?: JSX.Element;
  disabled?: boolean;
  invalid?: boolean;
  masked?: boolean;
  multiline?: boolean;
  autoFocus?: boolean;
  /** Enter submits and leaves the focus here, for a field that is used again at once. */
  keepsFocus?: boolean;
  /** No border or fill, for a field that is part of a larger surface. */
  bare?: boolean;
  testID?: string;
  /** Layout only. */
  class?: string;
  ref?: (ref: InputRef) => void;
  onChange?: (value: string) => void;
  onSubmit?: (value: string) => void;
  onKeyDown?: (key: string) => void;
  onFocus?: () => void;
  onBlur?: () => void;
}

/** A text field. With `multiline` it grows with its text up to 256 points. */
export function Input(props: InputProps) {
  const editable = trackEditable();
  return (
    <View
      class={cx(
        "flex-row items-center gap-2 border",
        props.bare ? "border-transparent" : "border-input bg-input/32 focus-within:border-ring focus-within:ring-2 focus-within:ring-ring/24",
        props.invalid && "border-destructive/64 focus-within:border-destructive",
        props.disabled && "opacity-64",
        boxes[props.size ?? "default"],
        props.class,
      )}
    >
      <If when={props.icon}>{(icon) => <Icon name={icon()} size="sm" />}</If>
      <Base
        ref={props.ref}
        class={cx(
          "min-w-0 flex-1 font-sans text-foreground placeholder:text-muted-foreground",
          onPhone() ? "text-base" : props.size === "compact" ? "text-xs" : "text-sm",
          props.multiline && "max-h-64 min-h-16 py-1.5",
          onPhone() && !props.multiline && "self-stretch",
        )}
        value={props.value}
        defaultValue={props.defaultValue}
        placeholder={props.placeholder}
        accessibilityLabel={props.accessibilityLabel}
        readonly={props.disabled}
        masked={props.masked}
        multiline={props.multiline}
        autoFocus={props.autoFocus}
        submitBehavior={props.keepsFocus ? "submit" : undefined}
        autoCorrect={false}
        autoCapitalize="none"
        testID={props.testID}
        onFocus={() => {
          editable.onFocus();
          props.onFocus?.();
        }}
        onBlur={() => {
          editable.onBlur();
          props.onBlur?.();
        }}
        onKeyPress={(event) => props.onKeyDown?.(event.key)}
        onChange={(event) => props.onChange?.(event.value)}
        onSubmit={(event) => props.onSubmit?.(event.text)}
      />
      {props.trailing}
    </View>
  );
}

/** A field with the search icon. */
export function SearchInput(props: Omit<InputProps, "icon">) {
  return <Input {...props} icon="search" />;
}

/** A caption above a control, with help or error text below it. */
export function Field(props: { label: string; help?: string; error?: string; children?: JSX.Element; class?: string }) {
  return (
    <View class={cx("gap-1.5", props.class)}>
      <Text class="text-sm font-medium text-foreground">{props.label}</Text>
      {props.children}
      <If when={props.error || props.help}>
        {(text) => <Text class={cx("text-xs", props.error ? "text-destructive-foreground" : "text-muted-foreground")}>{text()}</Text>}
      </If>
    </View>
  );
}
