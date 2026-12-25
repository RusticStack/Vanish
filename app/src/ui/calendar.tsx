import { Calendar as Base, type CalendarValue } from "nsh/base";
import { cx } from "./cx";
import { onPhone } from "./form";

export type { CalendarValue };

/** Picks a day (`"2026-12-23"`). */
export function Calendar(props: {
  value?: CalendarValue;
  firstDayOfWeek?: number;
  /** The first day that can be picked. */
  from?: string;
  onChange?: (value: CalendarValue) => void;
}) {
  return (
    <Base
      value={props.value}
      firstDayOfWeek={props.firstDayOfWeek}
      disabledMatcher={props.from ? { before: props.from } : null}
      previousAccessibilityLabel="Previous"
      nextAccessibilityLabel="Next"
      class={onPhone() ? "w-full gap-1" : "w-64 gap-2"}
      headerClass={cx("flex-row items-center justify-between", onPhone() ? "h-12" : "h-8")}
      rowClass="flex-row justify-between"
      itemClass={cx(
        "items-center justify-center rounded-lg px-1 text-foreground hover:bg-accent selected:bg-primary selected:text-primary-foreground disabled:opacity-64 data-outside:text-muted-foreground data-today:border data-today:border-input focus-visible:ring-2 focus-visible:ring-ring",
        onPhone() ? "h-12 min-w-12 text-base" : "h-8 min-w-8 text-sm",
      )}
      onChange={(event) => props.onChange?.(event.value)}
    />
  );
}
