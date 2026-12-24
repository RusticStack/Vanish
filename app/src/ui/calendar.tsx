import { Calendar as Base, type CalendarValue } from "nsh/base";
import { cx } from "./cx";

export type { CalendarValue };

/** Picks a day (`"2026-12-23"`), or with `range` two of them. */
export function Calendar(props: {
  value?: CalendarValue;
  range?: boolean;
  firstDayOfWeek?: number;
  /** The first day that can be picked. */
  from?: string;
  class?: string;
  onChange?: (value: CalendarValue) => void;
}) {
  return (
    <Base
      value={props.value}
      range={props.range}
      firstDayOfWeek={props.firstDayOfWeek}
      disabledMatcher={props.from ? { before: props.from } : null}
      previousAccessibilityLabel="Previous"
      nextAccessibilityLabel="Next"
      class={cx("w-64 gap-2", props.class)}
      headerClass="h-8 flex-row items-center justify-between"
      rowClass="flex-row justify-between"
      itemClass="h-8 min-w-8 items-center justify-center rounded-lg px-1 text-sm text-foreground hover:bg-accent selected:bg-primary selected:text-primary-foreground disabled:opacity-64 data-outside:text-muted-foreground data-today:border data-today:border-input focus-visible:ring-2 focus-visible:ring-ring"
      onChange={(event) => props.onChange?.(event.value)}
    />
  );
}
