import { Progress as Base } from "nsh/base";
import { cx } from "./cx";

/** How far a job is, 0 to 100. Leave `value` out while the extent is unknown. */
export function Progress(props: { value?: number; accessibilityLabel: string; tone?: "primary" | "warning" | "destructive" | "success"; class?: string }) {
  const tone = () =>
    ({ primary: "bg-primary", warning: "bg-warning", destructive: "bg-destructive", success: "bg-success" })[props.tone ?? "primary"];
  return (
    <Base
      value={props.value}
      indeterminate={props.value === undefined}
      accessibilityLabel={props.accessibilityLabel}
      class={cx("h-1.5", props.class)}
      trackClass="h-1.5 w-full overflow-hidden rounded-full bg-input"
      indicatorClass={cx("h-1.5 rounded-full", tone())}
    />
  );
}
