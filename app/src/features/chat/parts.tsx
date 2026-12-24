// Small pieces that many rows share.
import { cleanup, Clipboard, signal, Text, View, type JSX } from "nsh";
import type { ChatIcon, ChatLine, ChatTime } from "vanish-native";
import { Button, cx, Icon, toast, tooltip, type IconName, type IconSize } from "../../ui";

/** Shown while the pointer is over the row or something in it has the focus. It keeps its room. */
export const onHover = "opacity-0 transition-opacity duration-200 group-hover:opacity-100 group-focus-within:opacity-100 motion-reduce:transition-none";

/** The text of the chat: 14 points with room between the lines. */
export const prose = "text-sm leading-relaxed";

/** The look of a work line's icon and words. */
export const looks: Record<ChatLine["look"], { icon: string; text: string }> = {
  quiet: { icon: "tint-muted-foreground", text: "text-muted-foreground" },
  failedCall: { icon: "tint-tool-error-icon/60", text: "text-muted-foreground" },
  notice: { icon: "tint-muted-foreground", text: "text-foreground/80" },
  warning: { icon: "tint-warning", text: "font-medium text-warning-foreground" },
  error: { icon: "tint-destructive", text: "font-medium text-destructive-foreground" },
};

/** An icon in the 24 point column all lines of work share. */
export function LineIcon(props: { name: ChatIcon | IconName; tint?: string; size?: IconSize; children?: JSX.Element }) {
  return (
    <View class="size-6 shrink-0 items-center justify-center">
      {props.children ?? <Icon name={props.name as IconName} size={props.size} class={props.tint} />}
    </View>
  );
}

export function Time(props: { time: ChatTime; class?: string }) {
  return (
    <View class={cx("shrink-0", props.class)} tooltip={tooltip(props.time.full)}>
      <Text class="select-none text-xs text-muted-foreground tabular-nums">{props.time.short}</Text>
    </View>
  );
}

/** Copies, and shows a check for a moment. */
export function CopyButton(props: { text: () => string | null | undefined; label: string; class?: string }) {
  const copied = signal(false);
  let timer: number | null = null;
  const stop = () => {
    if (timer !== null) clearTimeout(timer);
  };
  cleanup(stop);
  const copy = async () => {
    if ((await Clipboard.writeText(props.text() ?? "")) === "failed") {
      toast({ type: "error", title: "Failed to copy" });
      return;
    }
    copied.set(true);
    stop();
    timer = setTimeout(() => copied.set(false), 1000);
  };
  return (
    <Button
      variant="ghost-muted"
      size="icon-xs"
      icon={copied() ? "check" : "copy"}
      accessibilityLabel={copied() ? "Copied" : props.label}
      hint={copied() ? "Copied" : props.label}
      class={props.class}
      onPress={() => void copy()}
    />
  );
}

/** Text that is a button and looks like text. */
export function TextButton(props: { label: string; hint?: string; accessibilityLabel?: string; tone?: "muted" | "foreground" | "primary"; class?: string; onPress: () => void }) {
  return (
    <View
      role="button"
      class={cx("group shrink-0 rounded-sm focus-visible:ring-2 focus-visible:ring-ring", props.class)}
      accessibilityLabel={props.accessibilityLabel ?? props.label}
      tooltip={props.hint ? tooltip(props.hint) : undefined}
      onPress={props.onPress}
    >
      <Text
        class={cx(
          "select-none truncate group-hover:underline",
          props.tone === "primary" ? "text-info-foreground" : props.tone === "foreground" ? "text-foreground" : "text-muted-foreground",
        )}
      >
        {props.label}
      </Text>
    </View>
  );
}

const seconds = (ms: number) => Math.max(0, Math.floor(ms / 1000));

/** "5s", "2m 05s", "1h 02m". */
export function elapsed(ms: number): string {
  const all = seconds(ms);
  if (all < 60) return `${all}s`;
  if (all < 3600) return `${Math.floor(all / 60)}m ${String(all % 60).padStart(2, "0")}s`;
  return `${Math.floor(all / 3600)}h ${String(Math.floor((all % 3600) / 60)).padStart(2, "0")}m`;
}

/** The time now, once a second while the caller is on screen. */
export function clock() {
  const now = signal(Date.now());
  const timer = setInterval(() => now.set(Date.now()), 1000);
  cleanup(() => clearInterval(timer));
  return now;
}

/** A line for what is not there yet, or will not come. */
export const Quiet = (props: { children: JSX.Element; failed?: boolean }) => (
  <Text class={cx("text-xs", props.failed ? "text-destructive-foreground" : "italic text-muted-foreground")}>{props.children}</Text>
);
